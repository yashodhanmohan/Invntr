# `d6_eos`: siloxane D6 equation of state and the fundamental derivative $\Gamma$

Real-fluid properties of D6 (dodecamethylcyclohexasiloxane, $\mathrm{C_{12}H_{36}O_6Si_6}$, CAS 540-97-6)
from a multiparameter Helmholtz-energy equation of state. The instrument gives $p$, $Z$, $c$, $c_p$,
$c_v$, $s$, $h$ and the fundamental derivative of gas dynamics
$\Gamma = 1 + (\rho/c)(\partial c/\partial \rho)_s$. Its modes are `t_rho`, `t_p`, `sat_t`, `critical` and
`dew_gamma_min`.

## Which equation, and why

The equation is the 12-term Span-Wagner equation for nonpolar fluids, fitted to D6 by **P. Colonna,
N. R. Nannan and A. Guardone, "Multiparameter equations of state for siloxanes:
[(CH3)3-Si-O1/2]2-[O-Si-(CH3)2]i=1…3, and [O-Si-(CH3)2]6", Fluid Phase Equilib. 263 (2008) 115–130**
(doi:10.1016/j.fluid.2007.10.001). The Nature paper cites it as ref. 21 for every $\Gamma$ and $Z$
value, and calls it "the most accurate thermodynamic model available at present". It is the only
multiparameter EoS for D6 I found. Thol et al. (Ind. Eng. Chem. Res. 58 (2019) 9617, p. 2 of the
Paderborn preprint) write: "the development of a new equation of state for
dodecamethylcyclohexasiloxane (D6) was also planned. However, it was not possible to obtain a sample
with adequate purity at an affordable cost".

**I could not open the 2008 paper.** It is paywalled, and the Politecnico di Milano repository copy is
restricted. The coefficients come from an open-access document by its second author:

- **N. R. Nannan, *Advancements in nonclassical gas dynamics*, PhD thesis, TU Delft, 12 May 2009**
  (repository.tudelft.nl, file `File_2360bfc0-67e4-4000-a22b-a7cde86cdd7c`), **Section 3.3.3,
  pp. 67–71**. Chapters 2 and 6 cite the D6 equation of Sec. 3.3 as "the EoS documented in Ref. [33]",
  and [33] is the 2008 FPE paper. For example, p. 30 says: "Thermodynamic properties of this fluid are
  calculated with the EoS documented in Ref. [33] (see also Chap. 3 for details)."

CoolProp 8.1.0 documents its D6 equation as the same 2008 paper. Its published D6 critical point and
triple-point pressure match this transcription to $3\times10^{-8}$ and $6\times10^{-7}$ (see known
answers). That is independent evidence that the thesis coefficients are the published ones. I used
CoolProp's documented numbers only as a cross-check. I read or copied no CoolProp code.

## What was transcribed (thesis page numbers)

| Item | Where | Values |
|---|---|---|
| Residual Helmholtz form, 12 terms: exponents $d_i$, $t_i$, $l_i$ | Eq. (3.17), p. 68 | $d$ = 1,1,1,2,3,7,2,5,1,4,3,4; $t$ = 0.25, 1.125, 1.5, 1.375, 0.25, 0.875, 0.625, 1.75, 3.625, 3.625, 14.5, 12; $\exp(-\delta^{l})$ with $l$ = 0×6, 1,1,2,2,3,3 |
| $n_1 \dots n_{12}$, column D6 | Table 3.14, p. 70 | 1.6915619, −3.3796257, 0.3860904, 0.6459900e−1, 0.1058901, 0.4545683e−4, 0.7416928, −0.8810265e−1, −0.1737334, −0.1095137, −0.6269570e−1, 0.3745999e−1 (checked against the page image; $n_4$ is positive for D6 only) |
| Ideal part from $\bar C_P^0$ | Eqs. (3.15)–(3.16), p. 67–68 | — |
| Aly-Lee $\bar C_P^0 = \hat\alpha + \hat\gamma[(\hat\chi/T)/\sinh(\hat\chi/T)]^2 + \hat\varrho[(\hat\epsilon/T)/\cosh(\hat\epsilon/T)]^2$, row D6 | Eq. (3.18) p. 68, Table 3.13 p. 69 | $\hat\alpha$ = 468.7, $\hat\gamma$ = 981.2, $\hat\varrho$ = 686.7 J/(mol K); $\hat\chi$ = 1792.1, $\hat\epsilon$ = 786.8 K; valid 273–673 K |
| $M$, $T_c$, $p_c$, $v_c$, $T_{BP}$, $\omega$ | Table 3.15, p. 71 | 444.924 kg/kmol, 645.78 K, 961 kPa, 3.583 dm³/kg, 518.14 K, 0.7361 |
| $\bar R$ | p. 64 | 8.314472 J/(mol K) |
| Reference state | p. 70 | $h = s = 0$ for saturated liquid at the normal boiling point (taken as $T_{BP}$ = 518.14 K) |
| Triple point | Colonna, Guardone & Nannan, Phys. Fluids 19, 086102 (2007), Table I | 270.15 K |

The reducing values are $T_c$ = 645.78 K and $\rho_c = 1/v_c$ = 279.0957 kg/m³. They are **not** the
EoS's own critical point. The `critical` mode finds that point by solving
$(\partial p/\partial\rho)_T = (\partial^2 p/\partial\rho^2)_T = 0$: 645.75828 K, 9.614162 bar,
279.1813 kg/m³.

## How $\Gamma$ is computed

$\Gamma$ is computed analytically, with no finite differences. It is
$\Gamma = 1 + \frac{\rho}{2c^2}(\partial c^2/\partial\rho)_s$. Here
$(\partial c^2/\partial\rho)_s = p_{\rho\rho} + 2p_{\rho T}T' + p_{TT}T'^2 + p_T T''$, where
$T' = (\partial T/\partial\rho)_s = T p_T/(\rho^2 c_v)$, and $T''$ follows by the chain rule. Every
partial comes from Helmholtz derivatives up to third order: $\phi^r_{\delta\delta\delta}$,
$\phi^r_{\delta\delta\tau}$, $\phi^r_{\delta\tau\tau}$, and $\phi^0_{\tau\tau\tau}+\phi^r_{\tau\tau\tau}$ for
$\partial c_v/\partial T$. It is the same quantity as Eq. (1) of Colonna et al. (2007), with the
derivatives listed in their Appendix. A unit test checks it against a finite-difference
$(\rho/c)\,\partial c/\partial\rho$ taken along numerically solved isentropes at five states. They agree
within $10^{-5}$.

## Known answers (selftest, 11 cases)

Every expected value comes from outside this program.
- **Cases 1–6:** expected values and tolerances were fixed before the program first ran.
- **Case 7:** added after a review. It reuses case 6's closed-form value.
- **Cases 8–11:** check only the sign of published Γ values. Case 11 was added after I saw the
  dew-line result, and holds only the published sign.

**Read this first.** Cases 1 and 2 take their expected values from CoolProp's documentation. That is
an independent implementation of the same 2008 equation, not a primary source. They are the only
cases that pin all twelve $n_i$ tightly. Without them there are 9 cases:
- Cases 3–7 pin the ideal part and the four $d_i = 1$ terms.
- Cases 8–11 are sign checks.
- The thesis state tables (cross-checks below) agree to about $10^{-3}$, but come from an earlier
  version of the equation.

Whether cross-implementation cases are acceptable in a selftest is the maintainer's call.

1. **EoS critical point** against CoolProp 8.1.0's documented D6 critical point: 645.7582612 K,
   961415.98 Pa, 279.18083 kg/m³. This is an independent implementation of the same 2008 equation.
   Relative tolerances are $10^{-6}$ on T and $10^{-5}$ on p and ρ. The $10^{-5}$ covers a
   possibly different gas constant ($1.5\times10^{-6}$) and the solver tolerance. The case also
   checks the stated constants of Table 3.15 exactly.
2. **Triple-point vapour pressure** at 270.2 K: CoolProp documents 0.1597529988 Pa, relative
   tolerance $10^{-5}$. We get 0.1597528988 Pa.
3–5. **Ideal-gas limit** at 300, 450 and 600 K with $\rho = 10^{-8}$ kg/m³. The expected values are
   $Z = 1$, $c_p = c_p^0$ and $c_v = c_p^0 - R$ from Eq. (3.18), $c = \sqrt{\gamma R T}$, and the exact
   ideal-gas
   $\Gamma = (\gamma+1)/2 + (\gamma-1)(T/2\gamma)\,\mathrm{d}\gamma/\mathrm{d}T$. I evaluated them in
   closed form with a separate 50-digit script, not this program. **Note:** $\Gamma \to (\gamma+1)/2$
   holds only for constant $c_p^0$. For D6 the $\mathrm{d}\gamma/\mathrm{d}T$ term is −6.3e−5 at
   300 K, which is larger than the $10^{-6}$ tolerance, so the exact form is used.
6. **Second virial limit** at 500 K and $\rho = 10^{-3}$ kg/m³: $Z = 1 + B\rho$, with $B$ in closed form
   from the four $d_i = 1$ terms of Table 3.14. The absolute tolerance is $10^{-9}$, set by
   $C\rho^2 \approx B^2\rho^2 \approx 10^{-10}$.
7. **$(T, p)$ inversion** at the same state: the closed-form $p$ must return $\rho = 10^{-3}$ kg/m³
   in the vapour phase, with relative tolerance $10^{-9}$.
8. **Γ < 0 at the designed pre-shock state A**: 369.19 °C and 186.11 kg/m³. The thesis (Table 6.1)
   publishes $\Gamma_A = -0.1421$, and Colonna et al. 2007 (Table V) print the same state.
9. **0 < Γ < 1 at post-shock state B**: 364.05 °C and 127.54 kg/m³, published $\Gamma_B = 0.1576$.
10. **The same state B as $(T, p)$**: 637.2 K and 8.017 bar. The vapour root is expected, with
    0 < Γ < 1.
11. **D6 is a BZT fluid under this EoS family**: the minimum of $\Gamma$ along the dew line is below
   zero. Colonna et al. 2007, Table III, give $-0.220$.

Cases 8–11 check only signs. That is deliberate (see the cross-checks): the published values were made
with an earlier version of the equation and differ from it in the third digit.

## Cross-checks (reported, not known answers)

**Thesis Tables 6.1–6.3 (D6 states "computed with the EoS of Sec. 3.3").** At the printed (T, ρ):

| State | p published / ours (bar) | Γ published / ours | c published / ours (m/s) |
|---|---|---|---|
| A, 369.19 °C, 186.11 kg/m³ | 9.126 / 9.1311 | −0.1421 / −0.1411 | 35.22 / 35.258 |
| B, 364.05 °C, 127.54 kg/m³ | 8.017 / 8.0143 | 0.1576 / 0.1587 | 52.70 / 52.727 |
| Sonic S (Table 6.2), 357.35 °C, 67.82 kg/m³ | 5.57 / 5.5752 | 0.6337 / 0.6339 | 74.96 / 74.974 |
| Sonic S (Table 6.3), 356.87 °C, 63.46 kg/m³ | 5.33 / 5.3265 | 0.6598 / 0.6601 | 76.77 / 76.785 |

The pressure differs by up to 0.06 %, which rounding of the printed T and ρ cannot explain. Pressure
does not depend on $c_p^0$. My inference, not stated in any source, is that the residual equation
that made these tables was a pre-publication version of the published one. These are the same numbers as Colonna et al. 2007, Table V, whose text says the D6
equation was then "a manuscript submitted for publication" and $c_p^0$ was then a cubic polynomial. Its
Fig. 7 caption also gives a critical pressure of 961.366 kPa, against 961.416 kPa for the published
coefficients. Thesis state A is on the dew line in the source. With this EoS, saturation at 642.34 K
gives 9.13286 bar and 186.443 kg/m³, with $\Gamma_V = -0.1398$.

**Acentric factor.** I pre-registered $p_{sat}(0.7 \times 645.78\,\mathrm{K}) = 961\,\mathrm{kPa}\times10^{-1.7361}$
as a known answer. It missed the tolerance fixed in advance: 17661.6 Pa against 17645.1 Pa, a
difference of $9.4\times10^{-4}$ against $2\times10^{-4}$. I dropped it as a known answer and did not
widen the tolerance. With the EoS's own critical point (645.75828 K, 961416.2 Pa), the same definition
gives ω = 0.73609, which rounds to the stated 0.7361. So Table 3.15's ω was most likely computed that
way.

**Ideal-gas heat capacity against the thesis's ab initio values** (Table 3.7, the data the Aly-Lee
row was fitted to). The correlation gives 568.2 J/(mol K) at 300 K, against 568 in the table, and
856.4 J/(mol K) at 600 K, against 856. This is the only external check on the Aly-Lee row.

**The authors' model sound speed, 4TU dataset** (doi:10.4121/e29d584f-601a-43f3-a1c6-32ffe5770436,
`Fig2b_c-P_T_D6.xlsx`, column "Model", 372 °C isotherm, $P/P_c$ with $P_c$ = 9.61 bar).
- At $P/P_c$ = 0.1027 the file gives 105.5600 m/s and we give 105.5598 m/s, a difference of
  $-1.6\times10^{-6}$. At such a low pressure c depends strongly on $c_p^0$, so this supports the
  Aly-Lee correlation being the one the authors used.
- At higher $P/P_c$ the differences are irregular in sign and size: +0.18 %, +0.42 %, +0.22 %,
  +0.03 %, … +2.7 % at 0.968, and −17.5 % at 0.989. That is not how two smooth models differ. The
  model column looks digitised or interpolated from a plot, so I did not use it as a known answer.

**Normal boiling point.** $p_{sat}(518.14\,\mathrm{K})$ = 101392.6 Pa, against 101325 Pa (+0.07 %).

**Γ along the dew line** (`dew_gamma_min`). $\Gamma^V_{min} = -0.2299$ at 639.84 K
(8.7983 bar, 167.69 kg/m³). $\Gamma^V < 0$ from 630.62 K to 643.35 K. Colonna et al. 2007 (Table III,
with the pre-publication equation) give −0.220.

**Nature 660, 368 (2026), Table 2.** Tests are computed with `t_p`, `phase = vapor`, at the printed
$T_A$ and $P_A$. The "corners" columns show the range over $T_A \pm 0.05$ K and $P_A \pm 0.005$ bar,
half a unit of the printed digits.

| Test | $P_A$, $T_A$ | Z paper / ours (corners) | Γ paper / ours (corners) | $P_{sat}$ paper / ours (bar) | c paper / ours (m/s) |
|---|---|---|---|---|---|
| 1 | 2.67 bar, 372.0 °C | 0.88 / 0.8785 (0.8782–0.8787) | 0.88 / 0.8839 (0.8836–0.8842) | 9.53 / 9.526 | 100.0 / 97.05 |
| 2 | 9.30 bar, 372.0 °C | 0.43 / 0.4354 (0.4333–0.4374) | −0.02 / −0.0163 (−0.0190 to −0.0133) | 9.53 / 9.526 | 45.7 / 40.34 |
| 3 | 8.90 bar, 368.5 °C | 0.45 / 0.4512 (0.4494–0.4530) | −0.12 / −0.1130 (−0.1215 to −0.1046) | 9.00 / 9.039 | 47.5 / 41.64 |
| 4 | 8.90 bar, 367.5 °C | 0.43 / 0.4311 (0.4285–0.4336) | −0.21 / −0.2198 (−0.2292 to −0.2102) | 8.90 / 8.905 | 46.4 / 38.07 |

- **Z and Γ agree with the paper within the rounding of its inputs in every test.** The sign of Γ
  agrees too: positive for test 1, negative for tests 2–4.
- $P_{sat}$ agrees for tests 1, 2 and 4. Test 3's 9.00 bar is 0.4 % below ours. It is also
  inconsistent with the paper's own 8.90 bar 1 K lower (our slope is 0.135 bar/K), which suggests
  rounding or a typo in the paper.
- Test 4 is 0.05 % below our dew pressure. Under `phase = auto` it lies on the vapour side, with a
  warning that the phase flips within 1 %.
- **The paper's c does not come from this EoS.** Its Methods section says c was obtained "by
  extrapolation of the available experimental speed-of-sound data" (ref. 24, Mercier et al., J. Chem.
  Eng. Data 68 (2023) 561) with cubic fits along isotherms. The EoS gives 3–18 % lower c. That is the
  same direction as the paper's remark that the existing D6 models are not accurate enough near the
  dew line.

## Validity limits, refusals and warnings

- **$T_K$**: refused below 270.15 K (triple point) and above 673 K (the top of the $c_p^0$ range,
  which the thesis says is about the decomposition temperature in stainless steel). Warned for
  270.15–273 K, where $c_p^0$ is extrapolated.
- **Pressure**: refused above 30 MPa, both as input and as the result of `t_rho`. **Unsure:** neither
  open source states a pressure limit for this EoS. 30 MPa is CoolProp's documented limit for its
  implementation, a secondary source. Non-positive pressures are refused.
- **Inside the dome** (`t_rho`, below the EoS critical T):
  - A density between a saturated density and its spinodal is returned as `inside_dome`, with a
    metastable warning.
  - A density between the two spinodals is refused.
  - Below about 0.9 $T_c$ this 12-term form has extra loops inside the dome, where
    $(\partial p/\partial\rho)_T$ changes sign four times. Only the outermost zeros are used as
    spinodals.
- **`t_p` on the saturation line**: refused when $|p - p_{sat}| \le 10^{-9} p_{sat}$ and
  `phase = auto`. A forced `phase` follows its branch up to the spinodal and warns when the state is
  metastable. `phase = auto` warns when $p$ is within 1 % of $p_{sat}$.
- **`sat_t`**: refused at or above the EoS critical temperature, 645.75828 K. That is not the stated
  645.78 K.
- **Near the critical point**: a warning is given for $|T/T_c - 1| < 0.02$ and $|\rho/\rho_c - 1| < 0.5$.
  The form has no critical-region terms. The thesis (Sec. 3.3.4) says the siloxane equations fitted
  this way are "not intended for high accuracy in the critical region". The Nature paper's own region
  of interest lies inside this band.

## Agreement between machines

- `replay_rel_tol` is $10^{-9}$, and all maths goes through `libm` 0.2.15.
- Γ is 1 plus a term that can be near −1. It is declared with an absolute tolerance of $10^{-12}$.
- h and s are differences from the reference-state offset, so they can be near zero. They are
  declared with absolute tolerances of $10^{-6}$ J/kg and $10^{-9}$ J/(kg K).
- These readings sit at flat extrema and are declared with relative tolerance $10^{-6}$:
  - the location of the dew-line minimum, and $p_{sat}$ and ρ there;
  - the critical density, and $p_c$ and $Z_c$, which are found from the minimum of
    $(\partial p/\partial\rho)_T$.

## What it does not cover

- Transport properties (viscosity, thermal conductivity) and surface tension.
- Mixtures, or D6 with decomposition products.
- Two-phase mixture properties at a given quality. `sat_t` gives the end states only.
- Accuracy statements. The 2008 paper's uncertainty estimates were not available to me.
  - The ideal-gas heat capacity rests on ab initio frequencies, with about 5 % uncertainty
    (Colonna et al. 2007). Γ in the dense vapour is sensitive to it: Γ_min moved by about ±0.05 for
    ±5 % $c_p^0$ in 2007 Table IV.
  - The Nature paper and its referees say the existing D6 models are not accurate enough for Γ in the
    dense vapour. This instrument reproduces the model; it does not settle that question.
- The 2008 paper's own stated validity range, uncertainties and any check values. I did not open
  it.
- Which $c_p^0$ the 2008 paper and the Nature authors' model use. The low-pressure point of the 4TU
  file and the Γ agreement point to the Aly-Lee form, but no source I read says so.
- The 2008 equation with the cubic-polynomial $c_p^0$ of Colonna et al. 2007. That polynomial's
  coefficients were not printed in the sources I could open.

## Licence

MIT OR Apache-2.0. The equation's coefficients are published numbers from the sources above. The
implementation was written from the equations, with no code taken from CoolProp, REFPROP, FluidProp or
any GPL source. Dependencies: `serde_json` and `libm` (both MIT/Apache-2.0).
