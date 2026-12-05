# Notes & Sources for `heat_exchanger`

Licence: **MIT OR Apache-2.0**. All Rust modules ([`src/convection.rs`](src/convection.rs), [`src/hx.rs`](src/hx.rs), [`src/solver.rs`](src/solver.rs), [`src/main.rs`](src/main.rs)) were written from scratch in pure Rust using only `serde_json` (`crates.io`); no external code or GPL-licensed libraries were ported or wrapped.

---

## Primary Sources Read & Used

1. **John H. Lienhard IV & John H. Lienhard V (2024), *A Heat Transfer Textbook*, 6th ed.** (MIT Press / Phlogiston Press, downloaded from `https://ahtt.mit.edu/wp-content/uploads/2024/04/AHTTv600.pdf` during verification):
   - **Chapter 2 (§2.4, pp. 78–84, Eqs. 2.32–2.36, Example 2.10):** Series thermal-resistance formulation for planar and cylindrical overall heat transfer coefficient $U$ referenced to inside or outside tube area, plus fouling resistances $R_f''$.
   - **Chapter 3 (§3.2–3.4, pp. 107–137, Eqs. 3.13–3.24, Table 3.1, Examples 3.1–3.6, Problems 3.4, 3.18, 3.20, 3.29, 3.39, 3.42):** LMTD definition and $C_h = C_c$ limit, Bowman–Mueller–Nagle $P$–$R$ correction factor $F$, Shamsundar's reciprocity relation $F(P, R) = F(PR, 1/R)$, $\varepsilon\text{-NTU}$ forward/inverse relations, single-stream ($C_r \to 0$) limit $\varepsilon = 1 - e^{-\mathrm{NTU}}$, balanced counterflow limit $\varepsilon = \mathrm{NTU}/(1+\mathrm{NTU})$, and Second-Law entropy generation rate $\dot{S}_{\mathrm{gen}}$.
   - **Chapter 7 (§7.2–7.5, pp. 352–387, Eqs. 7.22–7.50, Table 7.4, Examples 7.2–7.4, 7.6, 7.7):** Laminar pipe Nusselt numbers ($3.657$ for const-$T_w$, $4.364$ for const-$q''_w$), laminar isothermal-wall entry-length correlation Eq. (7.29), Gnielinski correlation Eq. (7.41), Filonenko smooth-tube Darcy friction Eq. (7.42), Petukhov variable-viscosity corrections Eq. (7.44) ($\mathrm{Nu}$) and Eq. (7.46) ($f$ for pressure drop), Haaland Eq. (7.50), Bhatti–Shah rough-wall correlation Eq. (7.49) and roughness Reynolds number $\mathrm{Re}_\varepsilon$ Eq. (7.48), hydraulic diameter $D_h = 4A_c/P$ Eq. (7.60), and Table 7.4 laminar noncircular duct Nusselt numbers.
2. **Frank P. Incropera, David P. DeWitt, Theodore L. Bergman & Adrienne S. Lavine, *Fundamentals of Heat and Mass Transfer* (Chapters 8 & 11):**
   - **Table 8.2:** Fully developed laminar concentric-annulus Nusselt numbers $\mathrm{Nu}_{ii}$ and $\mathrm{Nu}_{oo}$ with one surface insulated and the opposing surface at constant temperature ($r^* = D_i/D_o \in \{0, 0.05, 0.10, 0.25, 0.50, 1.00\}$).
   - **Eq. (8.60):** Dittus–Boelter correlation (McAdams 1942 form $\mathrm{Nu}_D = 0.023\,\mathrm{Re}_D^{0.8}\mathrm{Pr}^n$, $n = 0.4$ heating, $n = 0.3$ cooling).
   - **Example 11.1:** Counterflow concentric-tube lubricating-oil cooler sizing benchmark (annular laminar oil + inner-tube turbulent water).
3. **Ramesh K. Shah & Dušan P. Sekulić (2003), *Fundamentals of Heat Exchanger Design*, John Wiley & Sons (Chapter 3, Table 3.3 & Table 3.6):**
   - Analytical $\varepsilon\text{-NTU}$ relations for `shell_and_tube_1_2n`, `shell_and_tube_n_2n` ($N$ shell passes in series via single-shell $\varepsilon_1$ composition), `crossflow_cmax_mixed`, `crossflow_cmin_mixed`, and `crossflow_both_mixed` (including the non-monotonic turning point where $\varepsilon$ reaches a local peak before decaying to $1/(1 + C_r)$).
4. **W. M. Kays & A. L. London (1984), *Compact Heat Exchangers*, 3rd ed., McGraw-Hill:**
   - Standard $\varepsilon\text{-NTU}$ formulation and crossflow/shell-and-tube limiting values.
5. **R. A. Bowman, A. C. Mueller & W. M. Nagle (1940), "Mean Temperature Difference in Design," *Trans. ASME*, 62(4), 283–294:**
   - Exact LMTD correction factor $F(P, R)$ formulation for 1-2 and 2-4 shell-and-tube exchangers. *(Note on Lienhard Example 3.4: the textbook solves graphically to two significant digits $F = 0.92$, yielding $A = 121.2\,\mathrm{m}^2$, whereas the exact analytical Bowman–Mueller–Nagle formula gives $F = 0.926589$ and $A = 120.354\,\mathrm{m}^2$.)*
6. **J. L. Mason (1954), "Heat Transfer in Cross-Flow," *Proc. 2nd U.S. Natl. Congr. Appl. Mech.*, pp. 801–805; and B. S. Bačlić (1978), "A Simplified Formula for Cross-Flow Heat Exchanger Effectiveness," *ASME J. Heat Transfer*, 100(4), 746–747:**
   - Exact Poisson-tail double/single series for single-pass crossflow with both streams unmixed:
     $$\varepsilon = \frac{1}{C_r\,\mathrm{NTU}} \sum_{n=0}^{\infty} P(n+1, \mathrm{NTU})\, P(n+1, C_r\,\mathrm{NTU})$$
     where $P(n+1, x) = \sum_{k=n+1}^{\infty} e^{-x} x^k / k!$. Cross-checked analytically at $C_r = 1$ against Bačlić Eq. (8) $\varepsilon = 1 - e^{-2\,\mathrm{NTU}}[I_0(2\,\mathrm{NTU}) + I_1(2\,\mathrm{NTU})]$ and **M. Abramowitz & I. A. Stegun (1964), *Handbook of Mathematical Functions*, NBS AMS-55, Table 9.8 (p. 416)** at $x = 2$ and $x = 4$ to $>13$ significant digits. (Not approximated by the 1–2% explicit Drake/Holman curve-fit.)
7. **R. K. Shah & A. L. London (1978), *Laminar Flow Forced Convection in Ducts*, Academic Press:**
   - **Eq. (521):** Exact analytical concentric-annulus laminar friction constant $f\cdot\mathrm{Re}(r^*) = 64(1-r^*)^2 / [1 + {r^*}^2 - (1-{r^*}^2)/\ln(1/r^*)]$ (with Taylor continuation around $r^* \to 1 \implies 96$).
   - **Eqs. (339), (342), (343):** 5th-degree polynomial correlations for rectangular-duct laminar $f\cdot\mathrm{Re}$, $\mathrm{Nu}_T$, and $\mathrm{Nu}_{H1}$ across aspect ratio $\alpha^* \in [0, 1]$.
   - **Table 100:** Concentric-annulus $\mathrm{Nu}_{ii}(r^*)$ and $\mathrm{Nu}_{oo}(r^*)$ interpolated via natural cubic spline (in $(\ln r^*, \ln\mathrm{Nu}_{ii})$ for inner wall and linear $r^*$ for outer wall).
8. **V. Gnielinski (1976), *Int. Chem. Eng.*, 16(2), 359–368; G. K. Filonenko (1954); B. S. Petukhov (1970); C. F. Colebrook (1939); S. E. Haaland (1983); M. S. Bhatti & R. K. Shah (1987):**
   - Exact turbulent smooth- and rough-wall Nusselt and Darcy friction formulations, solved implicitly for Colebrook–White using damped Newton iteration from Haaland's seed.

## What Was Read vs. Ported

- All primary references above were consulted for governing equations, validity intervals, and verified benchmark test cases.
- **Nothing was ported** from any external software package, GPL repository, or third-party heat exchanger library. Even `ln_gamma` (9-term Lanczos approximation), Poisson tail summation, Colebrook Newton solver, cubic splines, and Mason/Brent inverters are original Rust implementations.

## What the Model Does NOT Cover

- **Temperature-dependent fluid properties along the exchanger:** Bulk fluid properties ($\rho, c_p, \mu, k$) must be supplied at representative mean temperatures (optional $\mu_w$ supports wall-to-bulk liquid viscosity ratio corrections on smooth walls via Petukhov Eqs. 7.44/7.46, not gas $(T_b/T_w)^n$ corrections or piecewise sub-heat-exchanger discretization).
- **Phase-change boiling and condensation correlations:** Isothermal condensing/boiling streams are supported thermally via `hot_isothermal=true` or `cold_isothermal=true` ($C_r = 0$), provided $h$, $U$, or $UA$ is given; two-phase convective condensation/boiling $h$ and Lockhart–Martinelli pressure drop are not modeled.
- **External crossflow / tube-bank / shell-side baffle geometry:** Shell-side $h$ and $\Delta p$ (e.g. Bell–Delaware window/bypass/leakage streams, Zhukauskas tube-bank crossflow, fin efficiency $\eta_f$, plate-fin $j$/$f$ Colburn curves) are not modeled; internal duct correlations apply to passages with defined hydraulic diameter $D_h$, or the user supplies an external/shell-side $h$ or overall $U$.
- **Liquid metals ($\mathrm{Pr} \ll 0.5$):** Gnielinski refuses below its denominator breakdown / low-$\mathrm{Pr}$ gas boundary and warns for $\mathrm{Pr} < 0.5$; Skopinski/Seban–Shimazaki liquid-metal correlations are not included.
- **Longitudinal wall heat conduction, heat losses to ambient, maldistribution, transient response, and thermal radiation.**
- **Simultaneous turbulent entrance-length correlations:** Short-tube turbulent correction `1 + (D_h/L)^{2/3}` follows Gnielinski (1976); laminar thermally developing flow assumes hydrodynamically developed entrance per Lienhard Eq. (7.29) and only applies to circular tubes with constant wall temperature.
