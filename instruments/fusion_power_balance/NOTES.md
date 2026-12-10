# `fusion_power_balance`: zero-dimensional D-T power balance, gain $Q$ and the Lawson triple product

A steady, uniform D-T plasma at one temperature. This instrument answers two questions:

1. **What does this plasma do?** Its fusion, alpha, bremsstrahlung and transport power densities, its
   own gain $Q$, and the best $Q$ it could reach if confinement were perfect.
2. **What would it need?** The $n_e\tau_E$ and $n_e T \tau_E$ required at this temperature for
   $Q = 1$, $Q = 10$, ignition, or any target $Q$, and how far the plasma is from each.

The reactivity $\langle\sigma v\rangle$ is an **input** in $\mathrm{m^3/s}$. This instrument does not
compute it, so it chains from a reactivity instrument in a recipe (`"reactivity_m3_s": "@rNNNN:<key>"`).
A `scan` mode takes a reactivity curve and returns the minimum required triple product, where it
sits, and the lowest temperature at which $Q = 1$ and ignition become possible.

## The limit every run states: is the reactivity from this temperature?

The instrument **cannot itself tell at what temperature the reactivity was evaluated.** An outside
review (2026-12-11) paired `temperature_keV = 0.9` with the D-T reactivity at 15 keV and got
`ignited: true` with no word of the mismatch. A reactivity from another temperature gives a wrong
answer, not an approximate one: near 1 keV a 1 % temperature error moves the D-T reactivity by
about 6 %. Since then:

- **Every run's `model` output states the limit**, and the `reactivity_m3_s` description says it.
- **Declare it and it is checked.** The optional `reactivity_temperature_K` (and
  `scan_reactivity_temperature_K` in a scan) is the ion temperature, in kelvin, at which the reactivity
  was evaluated. Chain it from the same reactivity run (`@rNNNN:ion_temperature_K`). If it differs
  from `temperature_keV` by more than 0.1 %, the run is **refused**, saying why. It is in kelvin
  because the kernel's unit table has no keV, so only a kelvin value can be unit-checked when chained.
- **Undeclared, it is only compared.** The program evaluates the Bosch-Hale Maxwellian D-T
  reactivity at `temperature_keV` (coefficients as printed in the MFE Formulary 2014, the same
  numbers as TRITA-ALF-2003-02 and arXiv:2506.06672 used by `fusion_reactivity`) and reports the
  ratio as `reactivity_over_bosch_hale_DT`. Beyond a factor 10 either way, `reactivity_plausible`
  is false and a warning says to check the temperature, the fuel and the units. That catches the
  review's 15-keV-at-0.9-keV pairing (77,000 times) and a $\mathrm{cm^3/s}$ value typed as
  $\mathrm{m^3/s}$ (a million times), which the old $10^{-21}$ ceiling missed below that ceiling.
  It is a warning, not a refusal, because a caller may have a good reason for another reactivity
  (a different fit, a non-Maxwellian tail). The Bosch-Hale value is never used in the balance.

## The classic mistake this instrument refuses

The **energy confinement time** $\tau_E = W/P_\mathrm{loss}$ is how fast the plasma would lose its
heat if heating stopped. It is **not** the pulse length. A discharge can last hours while its
$\tau_E$ is tens of milliseconds.

- **Warned above 1 s.** The largest energy confinement times in the compilation of Wurzel and Hsu
  (2022), Table VI, are 0.8 s (JET 1991, shots 26087 and 26095) and 0.69 s (JT-60U 1998). Every
  other tokamak, stellarator and spherical tokamak in that table is lower.
  - These are $\tau_E^* = W/P_\mathrm{heat}$ (their Eq. 53). While the plasma is still heating,
    that is *smaller* than the measured $\tau_E = W/(P_\mathrm{heat} - \mathrm{d}W/\mathrm{d}t)$
    (Eq. 49), so the measured values behind those entries are somewhat larger.
  - I searched for a separate record of measured $\tau_E$ and found none. The warning therefore says
    "above the values in that compilation", not "above anything ever measured".
- **Refused above 10 s.** ITER's design value is 3.7 s (ITER Final Design Report, Plant
  Description Document ch. 4, Table 4.3.1-1). 10 s is 2.7 times that. A larger value almost
  certainly means a pulse length was passed by mistake. The refusal says so and points to
  `pulse_length_s`.
- The schema deliberately has **no `maximum`** on `energy_confinement_time_s`. Otherwise the
  kernel's generic "must be at most 10 s" would pre-empt the instrument's own refusal, which explains
  the mistake. A first build with the maximum showed exactly that.
- **Pulse guard.** With the optional `pulse_length_s`:
  - $\tau_E \ge$ pulse is refused;
  - a pulse shorter than $10\,\tau_E$ is warned, because the steady-state balance assumes
    $\tau \gg \tau_E$ (Wurzel and Hsu Sec. III E; their Eq. 13 gives the pulsed case).

## Sources

| What | Source | Where |
|---|---|---|
| Power balance $P_\mathrm{abs} + P_c = P_B + 3nTV/\tau_E$; $Q_\mathrm{fuel} = P_F/P_\mathrm{abs}$ | S. E. Wurzel and S. C. Hsu, "Progress toward fusion energy breakeven and gain as measured against the Lawson criterion", Phys. Plasmas 29, 062103 (2022); open copy arXiv:2105.10954v4 | Eqs. (6), (7), (11), (14) |
| Required $n\tau_E = 3T / [(f_c + Q^{-1})\langle\sigma v\rangle\varepsilon_F/4 - C_B T^{1/2}]$; triple product | same | Eqs. (16), (22) |
| Published D-T minima: $n T\tau_E$ $4.6\times10^{20}$ ($Q = 1$) and $2.9\times10^{21}$ (ignition) at 14 keV; $n\tau_E$ $2.5\times10^{19}$ and $1.6\times10^{20}$ at 26 keV | same | Tables II and III |
| Ideal ignition temperature 4.3 keV | same | Sec. II A, Fig. 6 |
| $C_B = 5.34\times10^{-37}\,\mathrm{W\,m^3\,keV^{-1/2}}$ | same | text after Eq. (7) |
| The same $C_B$ from the NRL coefficient: $1.69\times10^{-32}\,\mathrm{W\,cm^3\,eV^{-1/2}}$ converts to $5.344\times10^{-37}$ | NRL Plasma Formulary (2019) | p. 58, Eq. (30) |
| Relativistic bremsstrahlung $\gamma(Z_\mathrm{eff}) = Z_\mathrm{eff}(1 + 1.78t^{1.34}) + 2.12t(1 + 1.1t + t^2 - 1.25t^{2.5})$, $t = T_e/m_ec^2$ | Wurzel and Hsu (their Ref. 137) | Eqs. (D1), (D2) |
| D + T → α (3.5 MeV) + n (14.1 MeV), $E_F$ = 17.6 MeV | NRL Plasma Formulary (2019) p. 44; Wurzel and Hsu Eq. (1) | — |
| Fuel dilution $P_\alpha = \tfrac{1}{4} n_e^2 (1 - \sum f_j Z_j)^2 \langle\sigma v\rangle E_\alpha$; $P_B \propto Z_\mathrm{eff}$ | MIT PSFC, *Magnetic Fusion Energy Formulary* (Hartwig and Podpaly), 2014 ed. | Sec. 12.2.1 |
| Conduction-only ignition $n\tau_E = 12T/(\langle\sigma v\rangle E_\alpha)$, $\langle\sigma v\rangle \approx 1.1\times10^{-24}T^2$, giving about $3\times10^{21}$ | J. Wesson, *Tokamaks*, 3rd ed., pp. 10–11, **as quoted** in the MFE Formulary 2014 | Sec. 12.3 |
| ITER 400 MW inductive design point | ITER Final Design Report, Plant Description Document, ch. 4 "Plasma Performance Assessment" (G A0 FDR 1 00-07-13 R1.0), fusion.qst.go.jp copy | Table 4.3.1-1 |
| Bosch-Hale D-T coefficients and tabulated $\langle\sigma v\rangle$, used to *write* the case inputs and, in the program, only for the plausibility comparison above | Bosch and Hale, Nucl. Fusion 32, 611 (1992), **as printed** in the MFE Formulary 2014 | Sec. 11, table "Bosch-Hale parametrization coefficients" |

I opened Wurzel and Hsu (arXiv v4), the NRL Formulary 2019, the MFE Formulary 2014 and the ITER FDR
chapter. **I did not open** Wesson's *Tokamaks*, Bosch and Hale (1992), or the paper behind Eq. (D2).
Their content here is as quoted by the sources I did open.

## Model and assumptions

All of these are stated in the `model` output of every run.

- **The reactivity is taken as given** for `temperature_keV` (see the section above).
- Zero-dimensional, steady state, **flat profiles** (one density, one temperature everywhere).
- **$T_i = T_e = T$.** Fusion uses $T_i$ and bremsstrahlung uses $T_e$; this model has one $T$.
- D-T fuel with $n_T/(n_D + n_T)$ = `tritium_fraction` (default 0.5).
  $P_\mathrm{fus} = n_D n_T \langle\sigma v\rangle E_F$ with $E_F$ = 17.6 MeV.
- Alphas carry 3.5 MeV and are **fully absorbed**. Neutrons escape.
- **Losses:**
  - transport $W/\tau_E$, with $W = \tfrac{3}{2}(n_e + n_i)T$;
  - bremsstrahlung $C_B\,Z_\mathrm{eff}\,n_e^2 T^{1/2}$, non-relativistic unless `relativistic_bremsstrahlung` is set.
  - **No** line radiation, synchrotron radiation, helium ash or alpha losses.
- **Impurities:**
  - `Z_eff` multiplies bremsstrahlung.
  - With `impurity_charge` $Z$, one impurity species dilutes the fuel:
    $n_\mathrm{fuel}/n_e = (Z - Z_\mathrm{eff})/(Z - 1)$, $n_\mathrm{imp}/n_e = (Z_\mathrm{eff} - 1)/(Z(Z - 1))$.
  - Without `impurity_charge`, $Z_\mathrm{eff} > 1$ raises radiation but **does not dilute** the
    fuel. That overestimates fusion, and it is warned.
- **Gain:** $Q = P_\mathrm{fus}/P_\mathrm{ext}$ with $P_\mathrm{ext} = W/\tau_E + P_B - P_\alpha$ and
  all external heating absorbed. This is Wurzel and Hsu's $Q_\mathrm{fuel}$, which equals
  $Q_\mathrm{sci}$ when $\eta_\mathrm{abs} = 1$.
  - When $P_\mathrm{ext} \le 0$ the plasma is ignited. `Q` is then `null`, `ignited` is true, and
    `Q_inverse` $= P_\mathrm{ext}/P_\mathrm{fus}$ stays finite.
- **Required values** use the same composition and losses as the plasma's own balance:
  $n_e\tau_E = c\,T / [A(E_\alpha/E_F + Q^{-1}) - B]$, where $P_\mathrm{fus} = A n_e^2$,
  $P_B = B n_e^2$ and $W = c\, n_e T$.
  - When the denominator is $\le 0$, bremsstrahlung outruns the heating at this temperature. No
    $\tau_E$ reaches that $Q$, so the value is `null` and `reachable_*` is false.
  - `Q_ceiling_perfect_confinement` $= P_\mathrm{fus}/(P_B - P_\alpha)$ is the best $Q$ there.
- **Conduction-only values** (suffix `no_radiation`) are always reported as well. They are finite
  wherever fusion happens.
- **Triple product** is $n_e T \tau_E$ with the electron density. Wurzel and Hsu use $n_i$, which is
  equal without dilution.
- **$Q$ rises monotonically with $\tau_E$.** $1/Q = (c\,T/(n_e\tau_E) + B)/A - E_\alpha/E_F$
  falls strictly as $\tau_E$ grows. Cases 10–11 check two points of it.

## Known answers (16 cases)

### What each case compares with

| Kind | Cases | What they show |
|---|---|---|
| A number printed in a publication | 1, 2, 3, 4, 13 (Wurzel and Hsu: the minima to within 3 %, the 4.3 keV ideal ignition temperature) | the instrument reproduces published Lawson numbers |
| A published formula, evaluated by my own separate script | 5 (Wesson's conduction-only condition, as quoted), 6, 7, 10, 11, 14, 15, 16 | the code does what the formulas say; both sides are mine |
| Internal consistency or a limit | 8, 9 | the two directions agree; zero reactivity gives zero |
| An order-of-magnitude check | 12 (ITER: $Q$ within a factor $\sqrt{10}$, powers within a factor 2) | **not a validation**; see below |

### Pre-registration

All of it is in this package, in `check/`:
- `fpb_cases.py` (with `fpb_ref.py` and `bh.py`) writes the expected values and tolerances. It was
  run before the instrument's code existed and implements only the formulas listed under Sources.
- `fpb_selftest.sha256` records each version's SHA-256 and UTC time; `fpb_selftest.v1.json` and
  `fpb_selftest.v2.json` are the earlier versions, `fpb_selftest.json` the current one.
- `make_manifest.py` copies the cases into `instrument.json`.
- `refusals.json` holds the pre-registered refusals and `refusals.py` checks a lab's journal
  against them (see "Refusals" below).
- The selftest file was hashed when first written (SHA-256 `9655e62c…`).
- After the first admit, case 5's **name** contained `\gtrsim`, which is outside Invntr's TeX subset,
  so the registry dry-run refused it.
  - I reworded that name only (v2 hash `cf882d93…` recorded in the same file, 2026-12-10 19:13 UTC;
    v1 was recorded at 19:06 UTC).
  - A script confirmed that every input and expectation is unchanged.
- **v3, 2026-12-11** (after the outside review): cases 14–16 added for the reactivity pairing,
  with their expected values from `bh.py` and `fpb_ref.py`, and `refusals.json`, all written and
  hashed (`e5b7b297…`) before the Rust change. A script confirmed that cases 1–13 are unchanged.
- No tolerance was changed after the instrument ran.

**Read this about cases 1, 2 and 13.** Wurzel and Hsu print two significant figures, and compute
$\langle\sigma v\rangle$ by numerically integrating the Bosch-Hale cross sections. My reference
script, with the Bosch-Hale *fit*, gave:

| | Reference script | Published | Difference | Rounding interval |
|---|---|---|---|---|
| Ignition triple product | $2.969\times10^{21}$ | 2.9 | 2.4 % above | ±1.7 % |
| $Q = 1$ triple product | $4.68\times10^{20}$ | 4.6 | 1.7 % above | ±1.1 % |

Both lie *outside* the pure rounding interval of the printed figures. I therefore set the tolerance
to 3 % before the instrument ran, as rounding plus about 1.5 % for the reactivity method and their
$1\,\mathrm{MeV} = 1.6\times10^{-13}\,\mathrm{J}$. This tolerance was chosen *after* seeing the
reference script's numbers.

The $n\tau_E$ values at 26 keV (2.53 and 1.57) and all the temperature locations agree within plain
rounding.

### Results (identical on macOS arm64 and Linux x86-64)

| # | Case | Source | Expected | Got | Pass |
|---|---|---|---|---|---|
| 1 | Ignition triple product at 14 keV | Wurzel and Hsu Table III | $2.9\times10^{21}$ ± 3 % | $2.9691\times10^{21}$ | ✓ |
| 1 | $Q = 1$ triple product at 14 keV | Table III | $4.6\times10^{20}$ ± 3 % | $4.6793\times10^{20}$ | ✓ |
| 2 | Ignition $n\tau_E$ at 26 keV | Table II | $1.6\times10^{20}$ ± 3 % | $1.5669\times10^{20}$ | ✓ |
| 2 | $Q = 1$ $n\tau_E$ at 26 keV | Table II | $2.5\times10^{19}$ ± 3 % | $2.5271\times10^{19}$ | ✓ |
| 3 | Ignition unreachable at 4.2 keV | Sec. II A (4.3 keV) | false | false | ✓ |
| 4 | Ignition reachable at 4.4 keV | Sec. II A | true | true | ✓ |
| 5 | Conduction-only ignition, $\langle\sigma v\rangle = 1.1\times10^{-24}T^2$ at 10 keV | Wesson pp. 10–11 via MFE Formulary | $3.116883\times10^{21}$ (closed form, $10^{-9}$) | $3.116883\times10^{21}$ | ✓ |
| 6 | 15 keV, $10^{20}$, $\tau_E$ = 1 s, $Z_\mathrm{eff}$ = 1.5 from carbon, 100 m³: 18 readings | Eqs. 6, 7, 11, 16; MFE 12.2.1 | closed form, $10^{-9}$ | all match (e.g. $Q$ = 3.8082438287) | ✓ |
| 7 | Relativistic bremsstrahlung, 20 keV, $Z_\mathrm{eff}$ = 2, $f_T$ = 0.4 | Eqs. D1–D2 | closed form, $10^{-9}$ | factor 1.0664696 | ✓ |
| 8 | $\tau_E$ = required for $Q$ = 10 gives $Q$ = 10 | internal consistency | 10, $10^{-9}$ | 10.000000000000018 | ✓ |
| 9 | Zero reactivity: zero power, $Q$ = 0, $Q$ = 1 unreachable | limit | exact | exact | ✓ |
| 10 | $Q$ at $\tau_E$ = 0.5 s (15 keV) | closed form | 1.7908976274 | 1.7908976274 | ✓ |
| 11 | $Q$ at $\tau_E$ = 1 s (15 keV) | closed form | 5.4021497814 | 5.4021497814 | ✓ |
| 12 | ITER 400 MW point, flat profiles | ITER FDR Table 4.3.1-1 | $Q \in [3.16, 31.6]$; $P_\mathrm{fus} \in$ [200, 800] MW; $W \in$ [160, 640] MJ; $P_B \in$ [10.5, 42] MW | $Q$ = 10.77; 371.8 MW; 322.7 MJ; 21.25 MW | ✓ |
| 13 | Scan 2–40 keV (Bosch-Hale): minima and ideal ignition temperature | Tables II–III, Sec. II A | 14 ± 0.5 keV, 26 ± 0.5 keV, 4.3 ± 0.05 keV; minima ± 3 % | 14.25 and 13.67 keV; 25.99 and 25.72 keV; 4.285 keV; $2.968\times10^{21}$, $4.677\times10^{20}$ | ✓ |
| 14 | 0.9 keV reactivity declared at 0.9 keV: accepted; ratio to Bosch-Hale 1; $Q$ ceiling | `bh.py`, `fpb_ref.py` | 1 and 0.9 keV ($10^{-9}$); plausible; $4.958692\times10^{-3}$ | as expected | ✓ |
| 15 | A $\mathrm{cm^3/s}$ value typed as $\mathrm{m^3/s}$ at 0.5 keV | `bh.py` | ratio $10^{6}$; not plausible | as expected | ✓ |
| 16 | The review's pairing: 15 keV reactivity at 0.9 keV, undeclared | `bh.py` | ratio 76,966.35; not plausible | as expected | ✓ |

**Case 12 (ITER), and why the match is closer than it deserves to be.** At ITER's published
volume-averaged values, the flat model gives:

| | This model | ITER FDR |
|---|---|---|
| $P_\mathrm{fus}$ | 372 MW | 400 MW |
| $W$ | 323 MJ | 320 MJ |
| $P_B$ | 21.3 MW | 21 MW |
| $Q$ | 10.8 | 10 |

That is a **cancellation**, not a validation:
- Peaked profiles raise fusion power above the flat estimate. The fusion-weighted ion temperature
  is well above the 8 keV average.
- Fuel dilution lowers it. ITER has 3.2 % helium plus beryllium and argon. With one $Z = 4$
  impurity carrying all of $Z_\mathrm{eff} = 1.66$, the same model gives $Q \approx 4$, and with
  $Z = 18$, $Q \approx 9$.
- The FDR's balance also has 18 MW of line radiation and 8 MW of synchrotron radiation, which
  this model leaves out, and a different $T_e$ (8.8 keV) and $T_i$ (8.0 keV).

The case was therefore pre-registered as an order-of-magnitude check: $Q$ within a factor
$\sqrt{10}$, the rest within a factor 2. The case runs without `impurity_charge`, and that warning
is part of the output.

## Limits, refusals and warnings

| Input | Refused | Warned |
|---|---|---|
| `temperature_keV` | outside 0.1–100 keV | — |
| `electron_density_m3` | outside $10^{15}$–$10^{23}\,\mathrm{m^{-3}}$ (the hint says inertial confinement is not steady state) | — |
| `energy_confinement_time_s` | $\le 0$ or $> 10$ s | above 1 s |
| `pulse_length_s` | $\tau_E \ge$ pulse | pulse $< 10\,\tau_E$ |
| `Z_eff` | outside 1–10, or above `impurity_charge` | $Z_\mathrm{eff} > 1$ without `impurity_charge` |
| `impurity_charge` | not a whole number from 2 to 92 | — |
| `tritium_fraction` | not strictly between 0 and 1 | — |
| `reactivity_m3_s` | negative | above $10^{-21}\,\mathrm{m^3/s}$ (the D-T maximum is about $8.95\times10^{-22}$ near 67 keV); more than a factor 10 from the Bosch-Hale D-T value at `temperature_keV` |
| `reactivity_temperature_K` | more than 0.1 % from `temperature_keV` (each point in a scan) | — |

Further warnings, not tied to one input:
- relativistic correction above 10 % while it is off. The factor is always reported as
  `brems_relativistic_factor`, and it is +8 % at 15 keV. Standing assumptions are stated in `model`,
  not as warnings, so that `warnings` stays reserved for things the caller should act on;
- ignited plasma;
- $Q = 1$ unreachable at this temperature;
- in `scan`, a minimum at the scan edge, or a threshold already crossed at the first point.

### Refusals

The kernel admits an instrument only on known answers that finish, so a refusal cannot be one. The
refusals are pre-registered in `check/refusals.json` instead, with the text their error must contain:
a 15 keV reactivity declared at 15 keV but paired with 0.9 keV, and a scan whose third reactivity is
declared 1 % away from its temperature. One accepted case (0.05 % off) checks the tolerance from the
other side. `check/refusals.py commands` prints their `invntr run` lines; after running them,
`check/refusals.py check lab/journal.jsonl` checks the outcomes. A Rust unit test covers the same
pairing. Results are under "Agreement between machines".

## Hostile inputs (outside review, 2026-12-11)

- **Fixed:** the reactivity/temperature pairing, and a $\mathrm{cm^3/s}$ value below the old ceiling
  (see the section at the top).
- **Stays, and why:** nothing else in the review's list for this instrument passed silently. Its
  refusals (temperature, density, $\tau_E$ above 10 s, $\tau_E \ge$ pulse, $Z_\mathrm{eff}$,
  NaN, text) all fired.

## Agreement between machines

- `replay_rel_tol` is $10^{-9}$, the kernel floor. All maths goes through `libm` 0.2.15
  (`sqrt`, `pow`).
- `P_external_W_m3`, `P_external_MW` and `Q_inverse` can pass through zero near ignition. They are
  declared `near_zero`.
- Verified with `invntr admit`, then `invntr challenge --seed=7 --count=8` on each machine, then
  `invntr agree`:
  - macOS arm64, kernel 0.2.2;
  - Linux x86-64 (Ubuntu, Landlock sandbox), kernel 0.2.2, rustc 1.99.1.
  - Result: the same source hash on both, and every run made on both machines agreed, with no
    differences. That covers the known answers, the challenges, and the example runs, including a
    chained input.
- **Repeated on 2026-12-11** after the pairing change (v3), on the same two machines and kernels,
  from source with a clean build on each: admit (16 known answers), the same challenge seed, the
  pre-registered refusals (`check/refusals.py`, all as expected on both), and example runs that
  chain `reactivity_temperature_K` from a `fusion_reactivity` run. `invntr agree` between the two
  journals: every run made on both machines agreed.

## What it does not cover

- **Profiles.** Wurzel and Hsu Eqs. (33), (38)–(40) give the peaking factors. They need
  $\langle\sigma v\rangle$ as a function of $T$ inside the instrument, so they are left out. Peaked
  profiles usually lower the required *peak* triple product.
- $T_i \ne T_e$, hot-ion modes, and ion-electron energy exchange.
- Line radiation, synchrotron radiation, helium ash accumulation, alpha-particle losses, and
  absorption efficiency $\eta_\mathrm{abs} < 1$ (that is, $Q_\mathrm{sci}$ vs $Q_\mathrm{fuel}$).
- Fuels other than D-T: D-D, D-³He, p-¹¹B.
- Pulsed or inertial plasmas (Wurzel and Hsu Eqs. 12, 19–21).
- Engineering gain $Q_\mathrm{eng}$.

## What I could not verify

- **Wesson's printed text.** Case 5 relies on the MFE Formulary's quotation of Wesson pp. 10–11.
- **Wurzel and Hsu's exact reactivity values.** They are not printed. The 3 % tolerance covers
  this, as explained above.
- **The relativistic factor (D2).** It is transcribed from Wurzel and Hsu. I did not open their
  Ref. 137. Case 7 checks only that the instrument evaluates D2 as printed.
- **A measured record for $\tau_E$.** I found none beyond Wurzel and Hsu's Table VI. That table
  lists $\tau_E^*$ (TFTR method), inferred from $\tau_E$ for JET and JT-60U, so a directly measured
  $\tau_E$ may be somewhat above 0.8 s. The 1 s warning and 10 s refusal leave room for that.

## Licence

MIT OR Apache-2.0. Written from the published equations above. No code was read or copied from any
plasma library. Dependencies: `serde_json` and `libm` (both MIT/Apache-2.0).
