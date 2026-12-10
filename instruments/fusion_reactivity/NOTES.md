# `fusion_reactivity`: thermal fusion reactivity $\langle\sigma v\rangle$ (Bosch-Hale)

This instrument gives the Maxwellian-averaged reactivity $\langle\sigma v\rangle$ for four reactions:

- D-T: $\mathrm{T(d,n)^4He}$
- the two D-D branches: $\mathrm{D(d,n)^3He}$ and $\mathrm{D(d,p)T}$
- D-³He: $\mathrm{^3He(d,p)^4He}$

The input is the **ion** temperature $kT_i$ in keV. It also gives:

- the log-slope $\mathrm{d}\ln\langle\sigma v\rangle/\mathrm{d}\ln T_i$;
- the D-T peak temperature (mode `peak`);
- the energy per reaction $Q$, the product energies and the charged-particle share;
- $\langle\sigma v\rangle Q$, so that the power density is $P = n_1 n_2 \langle\sigma v\rangle Q/(1+\delta_{12})$, with $\delta_{12} = 1$ for D-D.

`reaction = all` returns all four reactions at once. Any reaction outside its range comes back as null and is named in `warnings`. A single reaction outside its range is refused.

## Which formula, and where the numbers come from

The fit is **H.-S. Bosch and G. M. Hale, "Improved formulas for fusion cross-sections and thermal reactivities", Nucl. Fusion 32 (1992) 611–631** (doi:10.1088/0029-5515/32/4/I07). Its erratum is Nucl. Fusion 33 (1993) 1919.

**I could not open the paper or the erratum.** IOP and the INIS record are paywalled, and I found no open copy. Everything below comes from documents that reproduce the paper.

**The formula.** It is taken from arXiv:2506.06672 (2025), Appendix E, Eqs. (E1)–(E3):

$\theta = T\,/\,\bigl[1 - T(C_2 + T(C_4 + TC_6))/(1 + T(C_3 + T(C_5 + TC_7)))\bigr]$

$\xi = (B_G^2/4\theta)^{1/3}$

$\langle\sigma v\rangle = C_1\,\theta\,\sqrt{\xi/(m_rc^2\,T^3)}\;e^{-3\xi}$, in $\mathrm{cm^3/s}$ with $T$ in keV.

UWFDM-1268 Eqs. (3)–(5) (pp. 2–3, read from the page images) give the same formula. UWFDM-1268 lists no $B_G$; it computes it from its Eq. (2), $B_G = \pi\alpha Z_1Z_2\sqrt{2m_rc^2}$.

**The coefficients**, digit by digit:

| Source | What it gives | Digits |
|---|---|---|
| **TRITA-ALF-2003-02** (M. Johansson, *Direct Conversion of Fusion Energy*, KTH Master project, 2003; OSTI ETDE 20403669), **Appendix A, p. 44** | $B_G$, $m_rc^2$ and $C_1 \dots C_7$ for all four reactions | full (6 s.f.) |
| **arXiv:2506.06672**, Appendix E | D-T only | full |
| **UWFDM-1268** (Heltemes, Moses, Santarius, Univ. Wisconsin, April 2005), **Table 5** | all four reactions | 3 s.f. |

- I read the TRITA page as an image, because its OCR text is garbled (`3.412b7`, `G.41918`).
- **Caveat: TRITA prints these numbers as a Maple program listing.** I copied only the numbers, which are facts. You decide whether a printed listing counts as "code". No PlasmaPy, MFEFormulary, IMAS.jl or other implementation was opened. Their names came up in search results only.
- **D-T:** TRITA and arXiv:2506.06672 agree on every digit of all nine numbers.
- **D-D and D-³He:**
  - Only one source carries full digits of the $C_i$ (TRITA). All 24 numbers of UWFDM-1268 Table 5 for these three reactions (21 $C_i$, 3 $m_rc^2$) agree with it to 3 significant figures. **This is weaker than two full-digit sources. Treat the 4th to 6th digits of the D-D and D-³He $C_i$ as single-source.**
  - The $B_G$ values 31.3970 and 68.7508 also appear in the Bosch-Hale cross-section table as reproduced by Xie 2024 (arXiv:2410.18054, Fig. A.2). That makes two sources for $B_G$.
- **Check against a third-party evaluation.** UWFDM-1268 Table 6 holds 21 D-T and D-D values. This fit reproduces every one of them **exactly to the 3 printed figures**.
- **Physics check on $B_G$ and $m_rc^2$.** Bosch-Hale define $B_G = \pi\alpha Z_1Z_2\sqrt{2m_rc^2}$. With CODATA 2018 α this reproduces the printed D-T and D-D $B_G$ to $2\times10^{-7}$ and $9\times10^{-7}$ (unit test).
  - The printed D-³He $B_G$, 68.7508, is $1.75\times10^{-4}$ **below** $\pi\alpha\cdot 2\sqrt{2\cdot 1124572} = 68.7628$.
  - TRITA (reactivity table) and Xie 2024 (cross-section table) both print 68.7508, so I take it to be the paper's printed value, and this instrument uses it.
  - **UWFDM-1268 evidently used the computed 68.7628 instead.** With 68.7628, all seven of its D-³He Table 6 entries round exactly. With 68.7508, three of seven (1, 5 and 10 keV) differ in the third figure.
  - The choice moves D-³He by −0.36 % at 1 keV (68.7628 gives the lower value), and less at higher temperature.
  - Which value Bosch-Hale used to make their own Table VIII I could not check.
  - The $m_rc^2$ values are 8–9 keV above reduced masses computed from AME2020 ($8\times10^{-6}$ relative). I do not know why.

| | $B_G$ (√keV) | $m_rc^2$ (keV) | $C_1$ | $C_2$ | $C_3$ | $C_4$ | $C_5$ | $C_6$ | $C_7$ |
|---|---|---|---|---|---|---|---|---|---|
| D-T | 34.3827 | 1124656 | 1.17302e−9 | 1.51361e−2 | 7.51886e−2 | 4.60643e−3 | 1.35000e−2 | −1.06750e−4 | 1.36600e−5 |
| $\mathrm{D(d,n)^3He}$ | 31.3970 | 937814 | 5.43360e−12 | 5.85778e−3 | 7.68222e−3 | 0 | −2.96400e−6 | 0 | 0 |
| $\mathrm{D(d,p)T}$ | 31.3970 | 937814 | 5.65718e−12 | 3.41267e−3 | 1.99167e−3 | 0 | 1.05060e−5 | 0 | 0 |
| D-³He | 68.7508 | 1124572 | 5.51036e−10 | 6.41918e−3 | −2.02896e−3 | −1.91080e−5 | 1.35776e−4 | 0 | 0 |

## Validity ranges (refused outside)

| Reaction | Range of $kT_i$ | Source |
|---|---|---|
| D-T | 0.2–100 keV | UWFDM-1268 Table 7; arXiv:2506.06672 Eq. (E1) |
| $\mathrm{D(d,n)^3He}$ | 0.2–100 keV | UWFDM-1268 Table 7 |
| $\mathrm{D(d,p)T}$ | 0.2–100 keV | UWFDM-1268 Table 7 |
| D-³He | 0.5–190 keV | UWFDM-1268 Table 7 |

UWFDM-1268 notes that the $\mathrm{D(d,n)^3He}$ form has a pole near 1 MeV, so the fit is not to be used past its range.

## Accuracy stated by the authors

- **D-T:** de Souza et al. (2019) quote Bosch-Hale's Table VII as a "maximum deviation of the fit from the input data" of **0.25 %**, and say this "has no rigorous statistical meaning".
- **D-D and D-³He:** I could not read the per-reaction figures.
- The fit reproduces Bosch-Hale's own R-matrix evaluation. It is not a statement of how well that evaluation matches nature. The independent tables below show how far other evaluations differ.

## Known answers (selftest, 19 cases)

**Pre-registration.** The cases and tolerances were written to `check/selftest.json` before any Rust existed.
- Builders: `check/make_cases.py` from the cited tables, and `check/expected.py` for the closed forms.
- sha256 values and the UTC time are in `check/PREREGISTERED.sha256`: `c7b8d5c6…` for `selftest.json`, recorded 2026-12-11.
- `check/make_manifest.py` copies them into `instrument.json` with exactly one change, described below.
- I had seen UWFDM-1268 Tables 1 and 6 (the NRL and Bosch-Hale numbers) before setting the tolerances.

**One pre-registered check failed, and I removed it rather than widen it** (the manifest summary says so too, since 2026-12-11):
- The case was NACRE II, Table 5, $\mathrm{D(d,p)T}$ at $T_9 = 1$ ($86.17\,\mathrm{keV}$).
- Bosch-Hale gives $1.9093\times10^{-17}\,\mathrm{cm^3/s}$. NACRE II's band is $(1.17\text{–}1.25)\times10^{7}/N_A = (1.943\text{–}2.076)\times10^{-17}$, with adopted value $2.009\times10^{-17}$.
- So Bosch-Hale lies **5.0 % below NACRE II's adopted value** and 1.7 % below its band.
- The other three reactions in that case pass and stay.
- At $T_9 = 0.2$ the same reaction passes only through the 0.25 % widening: $1.82218$ against an edge of $1.82203\times10^{-18}$, while the raw edge is $1.8266\times10^{-18}$.

Results are on macOS arm64. Deviation = ours/expected − 1.

| # | Source of the expected value | Reaction(s), $T_i$ | Tolerance | Result |
|---|---|---|---|---|
| 1 | Formula evaluated outside this program (`check/expected.py`, 50 digits, mpmath) | all four, 0.9 keV | rel $10^{-11}$ | pass, $\le 2.4\times10^{-15}$ |
| 2 | same, plus the log-slope by 50-digit differentiation | all four, 15 keV | rel $10^{-11}$; slope $10^{-9}$ | pass, $\le 1.4\times10^{-15}$ |
| 3 | same | D-³He, 150 keV | rel $10^{-11}$ | pass, $9\times10^{-16}$ |
| 4 | UWFDM-1268 Table 6, a third-party evaluation of the fit (3 s.f.) | all four, 1 keV | rel 1 % | pass: DT −0.05 %, DDn +0.03 %, DDp −0.34 %, D³He +0.22 % |
| 5 | same | all four, 10 keV | rel 1 % | pass: −0.34 %, +0.04 %, +0.02 %, +0.29 % |
| 6 | same | all four, 100 keV | rel 1 % | pass: −0.03 %, +0.06 %, +0.18 %, −0.09 % |
| 7 | **de Souza et al. 2019, Table IV** (independent Bayesian R-matrix) | D-T, 0.2 keV | rel 3.5 % | pass, +1.05 % |
| 8 | same | D-T, 1 keV | rel 3.5 % | pass, +1.25 % |
| 9 | same | D-T, 4 keV | rel 3.5 % | pass, +2.96 % |
| 10 | same | D-T, 20 keV | rel 3.5 % | pass, +1.08 % |
| 11 | same | D-T, 50 keV | rel 3.5 % | pass, +2.43 % |
| 12 | **NACRE II** (Xu et al. 2013), Tables 7, 4, 5, 9: low–high band / $N_A$, ±0.25 % | all four, $T_9 = 0.012$ (1.034 keV) | band | pass |
| 13 | same | all four, $T_9 = 0.2$ (17.23 keV) | band | pass; DDp only through the 0.25 % widening (0.24 % below the raw edge) |
| 14 | same | DT, DDn, D³He at $T_9 = 1$ (86.17 keV) | band | pass; **DDp failed and was removed** (see above) |
| 15 | D-T peak between 40 and 100 keV: rising 40→50 keV (de Souza Table IV); lower at 100 than at 50 keV (NRL 2019 p. 45; UWFDM-1268 Table 6) | D-T, mode `peak` | [40, 100] | pass, 66.646 keV |
| 16 | Rising below the peak (every table above increases at 1 keV) | all four, 0.9 keV | slope > 0 | pass (6.34, 5.85, 5.84, 10.33) |
| 17 | Past the D-T peak (NRL 2019 p. 45) | D-T, 100 keV | slope < 0 | pass, −0.269 |
| 18 | Validity flags (UWFDM-1268 Table 7) | all, 0.3 keV | D-³He out, others in | pass |
| 19 | $Q$ from AME2020 mass excesses; product energies by exact two-body kinematics, both evaluated outside this program | all, 10 keV | rel $10^{-9}$ | pass, $\le 2.5\times10^{-13}$ |

**Requirement 4(a) is only partly met.**
- The requester asked for "the paper's own tabulated reactivities" (Table VIII, reprinted in the erratum).
- **I could not open Table VIII.** Cases 4–6 use UWFDM-1268 Table 6 instead. That is a third party's 3-figure evaluation of the same formulas, not the paper's table.
- Cases 1–3 check the code against the formula, not the transcription.

**What the independent tables say:**
- **de Souza et al. 2019** (Phys. Rev. C 99, 014619, arXiv:1901.04857, Table IV) states that Bosch-Hale's D-T Table VIII lies above their values at every temperature, by at most 2.9 %, at kT = 4 keV.
  - This fit is above theirs by 1.0–3.0 %. The largest gap is +2.96 % at 4 keV, matching their statement.
  - The tolerance of 3.5 % is their 2.9 % plus the fit's 0.25 %, rounded up.
- **NACRE II** (Xu, Takahashi, Goriely, Arnould, Nucl. Phys. A 918 (2013) 61, arXiv:1310.7099) is a potential-model/DWBA evaluation of the same reactions.
  - D-T, $\mathrm{D(d,n)^3He}$ and D-³He fall inside its raw stated bands at all three temperatures.
  - **$\mathrm{D(d,p)T}$ does not.** At 17.23 keV it is 0.24 % below the raw lower edge ($1.8222$ vs $1.8266\times10^{-18}$). It passes only through the pre-registered 0.25 % widening, and that 0.25 % is sourced for D-T only. At 86 keV it fails outright.
  - So **Bosch-Hale's $\mathrm{D(d,p)T}$ sits at or below NACRE II's lower band edge from about 17 keV up: 4–5 % below NACRE II's adopted values.**
  - NACRE II's $N_A\langle\sigma v\rangle$ carries no $1/(1+\delta)$ factor; its Eq. (31) puts $1/n!$ in the rate instead. That is the same convention as Bosch-Hale's $\langle\sigma v\rangle$.

## The older NRL Plasma Formulary table differs a lot at low temperature

The NRL Plasma Formulary 2019 (A. S. Richardson, p. 45) tabulates $\langle\sigma v\rangle$ from Duane's fits (UWFDM-1268: "based on data from Duane"). It is printed to 2 significant figures. Ratios Bosch-Hale / NRL:

| $T_i$ (keV) | D-T | D-D (both branches) | D-³He |
|---|---|---|---|
| 1 | **1.25** | **1.34** | **3.06** |
| 2 | 1.14 | 1.16 | 1.00 |
| 5 | 1.05 | 1.01 | 0.95 |
| 10 | 1.03 | 0.98 | 0.92 |
| 20 | 1.03 | 0.96 | 0.92 |
| 50 | 0.99 | 1.01 | 1.03 |
| 100 | 0.99 | 1.10 | 1.07 |

- **At 1 keV, NRL is 20 % below Bosch-Hale for D-T, 25 % below for D-D, and a factor of 3 below for D-³He.**
- NRL's 1 keV D-³He entry is printed as a bare $10^{-26}$, i.e. at most one significant figure.
- NRL is therefore not used as a known answer here.
- **For work near 1 keV, use Bosch-Hale (this instrument) and not the NRL table.** De Souza et al. and NACRE II both agree with Bosch-Hale there, within 1.3 % and inside the NACRE II band respectively.

## About "the D-T peak near 64 keV"

- **64 keV is the peak of the D-T *cross-section*** in centre-of-mass energy, not of the reactivity. Zhang & Diallo, arXiv:2610.36310, Table 1: $E_\mathrm{c.m.}$ = 64 keV, $E_D$ = 107 keV.
- **The thermal reactivity of this fit peaks at $kT_i = 66.65\,\mathrm{keV}$**, at $8.94\times10^{-22}\,\mathrm{m^3/s}$.
- The pre-registered check (case 15) only brackets it between 40 and 100 keV, because no opened source gives a sharper value.

## Energy per reaction

$Q$ is computed from AME2020 atomic mass excesses (Huang et al. and Wang et al., Chin. Phys. C 45 (2021) 030002/030003, file `mass_1.mas20`). The rows used are n, ¹H, ²H, ³H, ³He and ⁴He.
- Electron numbers balance, so $Q$ is the difference of atomic mass excesses. Electron binding (tens of eV) is ignored.
- Product energies use exact relativistic two-body kinematics at zero reactant energy, with nuclear masses $Au + \Delta - Zm_e$ (CODATA 2018 $u$ and $m_e$).

| Reaction | $Q$ (MeV) | Products (MeV) | Charged share |
|---|---|---|---|
| D-T | 17.589300 | α 3.560864, n 14.028436 | 0.20244 |
| $\mathrm{D(d,n)^3He}$ | 3.268909 | ³He 0.820184, n 2.448725 | 0.25091 |
| $\mathrm{D(d,p)T}$ | 4.032664 | T 1.010834, p 3.021830 | 1 |
| D-³He | 18.353055 | α 3.712331, p 14.640724 | 1 |

**The rounded textbook values differ from these:**
- NRL 2019 p. 44 gives α 3.5 and n 14.1 MeV for D-T, and α 3.6 and p 14.7 MeV for D-³He. The D-T figures are the mass-number split 1:4 of 17.6 MeV.
- At zero reactant energy the exact neutron energy is 14.028 MeV. At temperature $T$ the reacting pair adds roughly its Gamow-peak energy, tens of keV, which is **not** added here.
- I did not use the NRL energies as known answers: 14.03 does not round to 14.1.

## Refusals, warnings and limits

- **Ion temperature only.**
  - The input is `ion_temperature_keV`, a single temperature shared by both ion species.
  - Any other name (`electron_temperature_keV`, `T_keV`, …) is refused by the kernel's schema check before the program runs.
  - Run outside the kernel, the program refuses `electron_temperature_keV`, `Te_keV` and `T_e_keV` itself, saying why, and the ambiguous `T_keV`, `temperature_keV` and `T` too.
  - **Only the name guards it.** A number passed by reference (`ion_temperature_keV=@rNNNN:electron_temperature_keV`) arrives as a bare number, and the instrument cannot tell an ion temperature from an electron temperature. An outside review (2026-12-11) did exactly that: the run was ok, with no warning. The input's description now says so; checking what a referenced number really is stays the caller's job.
- **Outside the validity range:** a single reaction is refused, and the message names the range. Under `all`, that reaction is null and named in `warnings`; if no reaction is in range, the request is refused.
- **Mode `peak`:** works only for D-T. The others still rise at the top of their range, so they are refused.

What this instrument does not cover:
- non-Maxwellian ions (beams, fast tails) and different temperatures for the two species;
- spin-polarised fuel;
- plasma screening;
- T-T, T-³He, p-¹¹B and the other reactions;
- anything above 100 keV for D-T and D-D, or above 190 keV for D-³He.

Whether the Bosch-Hale cross-sections are bare-nucleus values (corrected for electron screening in the data) I could not check without the paper.

## Use in the 0.9 keV question

| $T_i$ (keV) | D-T (m³/s) | $\mathrm{D(d,n)^3He}$ | $\mathrm{D(d,p)T}$ | D-³He |
|---|---|---|---|---|
| 0.9 | 3.5599e−27 | 5.4241e−29 | 5.5580e−29 | 1.0500e−32 |
| 1 | 6.8569e−27 | 9.9330e−29 | 1.0166e−28 | 3.0568e−32 |
| 4 | 5.9745e−24 | 4.4467e−26 | 4.4279e−26 | 1.7097e−27 |
| 10 | 1.1362e−22 | 6.0227e−25 | 5.7813e−25 | 2.1261e−25 |
| 15 | 2.7399e−22 | 1.4810e−24 | 1.3900e−24 | 1.1754e−24 |
| 20 | 4.3302e−22 | 2.6027e−24 | 2.3990e−24 | 3.4821e−24 |

**The D-T reactivity at 10, 15 and 20 keV is $3.19\times10^{4}$, $7.70\times10^{4}$ and $1.22\times10^{5}$ times its value at 0.9 keV.** At 0.9 keV the log-slope is 6.3, so a 10 % error in $T_i$ moves $\langle\sigma v\rangle$ by about 80 %.

## Units

The kernel's unit table (v0.2.2) has no eV, keV or MeV. Declaring them makes `invntr units check` report a problem, so keV and MeV readings are left without a declared unit. Their names end in `_keV` or `_MeV`, and their descriptions state the unit.

Every keV/MeV reading has an SI twin with a checked unit: `ion_temperature_K` (K) and `Q_J_*` (J). Reactivities ($\mathrm{m^3/s}$, $\mathrm{cm^3/s}$) and $\langle\sigma v\rangle Q$ ($\mathrm{W\,m^3}$) are declared and checked.

## Agreement between machines

- All maths goes through `libm` 0.2.15 (`cbrt`, `sqrt`, `exp`, `log`).
- `replay_rel_tol` is $10^{-9}$.
- Re-checked on 2026-12-11 after a manifest-only change (the summary now names the removed NACRE II
  check; the input description states the by-reference limit): admitted on macOS arm64 and Linux
  x86-64 (kernel 0.2.2), `invntr challenge --seed=1 --count=12` on each, and `invntr agree` between
  the two journals: every run made on both machines agreed.
- `peak_T_keV_DT` sits at a flat maximum. It is declared with relative tolerance $10^{-6}$, although the bisection is a fixed 200 halvings and should give identical bits.

## Could not verify

- The paper itself: its Tables IV and VII (accuracy per reaction), its Table VIII (tabulated reactivities), and its stated validity ranges. The ranges are taken from UWFDM-1268 Table 7, plus arXiv:2506.06672 for D-T.
- **Which $B_G$ Bosch-Hale used for D-³He:** the printed 68.7508 or the computed 68.7628 (see above; 0.36 % at 1 keV).
- **What the 1993 erratum changed.** The IMAS.jl pull request #316 description and de Souza et al. (ref. [16]) say it reprints Table VIII. Whether it also changed coefficients I do not know. My two D-T sources (2003 and 2025) agree to every digit, and both D-D/D-³He sources agree to 3 figures.
- Full-digit D-D and D-³He coefficients from a second source (see above).
- The reason for the $1.75\times10^{-4}$ gap in the printed D-³He $B_G$.

## Licence

MIT OR Apache-2.0. The implementation was written from the published formula. No code from PlasmaPy or any other implementation was read or copied. Coefficients and table values are published numbers from the sources above. Dependencies: `serde_json` and `libm` (both MIT/Apache-2.0).
