# `plasma_current_diffusion`: Spitzer resistivity, current-diffusion time and inductive volt-seconds

This instrument measures how long a plasma takes to "forget" how its current was started, and what a
transformer would need to hold that current. It gives:

1. **Resistivity.** The parallel Spitzer resistivity from $T_e$, $n_e$ (through $\ln\Lambda$) and
   $Z_\mathrm{eff}$. Optional collisionless neoclassical factors can be applied.
2. **Diffusion time.** The resistive time $\tau_R = \mu_0 a^2/\eta$, and an elongated variant.
3. **Count.** How many diffusion times fit in a given pulse.
4. **Inductive drive.** The loop voltage, ohmic power and volt-seconds needed to hold a given plasma
   current with a transformer, and the flat-top an available flux swing would allow.

## Sources

| What | Source | Where |
|---|---|---|
| Transverse Spitzer resistivity $\eta_\perp = 1.03\times10^{-2}Z\ln\Lambda\,T^{-3/2}\,\Omega\,\mathrm{cm}$ ($T$ in eV) | NRL Plasma Formulary, 2019 ed. (open copy: library.psfc.mit.edu) | p. 29 |
| Electron-ion Coulomb logarithm, both branches | same | p. 34, item (b) |
| $\tau_e = 3\sqrt{m_e}(kT_e)^{3/2}/(4\sqrt{2\pi}\,n\lambda e^4)$; $\sigma_0 = ne^2\tau_e/m_e$ | same | p. 36 |
| Frictional force $(ne/\sigma_0)(0.51\,j_\parallel + j_\perp)$, so $\eta_\parallel = 0.51\,\eta_\perp$ for $Z = 1$ | same | p. 37 |
| $\eta_s = 0.51\,m_e/(n_ee^2\tau_e) \approx 1.65\times10^{-9}\ln\Lambda/T_\mathrm{keV}^{3/2}\,\Omega\,\mathrm{m}$ | J. Wesson, *Tokamaks*, 3rd ed., p. 71, **as quoted** in the MIT PSFC *Magnetic Fusion Energy Formulary* (2014) | Sec. 5.6.1 |
| Impurities: $\eta = Z_\mathrm{eff}\,\eta_s$; pure non-hydrogenic plasma: $N(Z)Z\eta_s$ with $N$ = 0.85 at $Z$ = 2 and 0.74 at $Z$ = 4 | Wesson p. 72, as quoted there | Sec. 5.6.1 |
| $\tau_R = \mu_0 a^2/\eta$ ("conventional resistive diffusion time"); Spitzer $\eta$ of his Eq. (8); published 1865 s (ITER), 151 s (SPARC), 430 s (JET) for $Z$ = 2, $T_e$ = 7 keV, $\ln\Lambda$ = 15 and the machine minor radius | R. Fitzpatrick, "A simple model of current ramp-up and ramp-down in tokamaks", Nucl. Fusion 66, 016012 (2026), open access, doi:10.1088/1741-4326/ae1308 | Sec. 1, Eqs. (8) and (14), Table 1 (journal numbering; the arXiv preprint 2508.03561 numbers $\tau_R$ as Eq. 15, and its v1 and v2 do not print the 1865, 151 and 430 s, which are in the journal version only) |
| Neoclassical $\eta_\parallel = \eta^\mathrm{Sp}_\parallel/(1 - (r/R_0)^{1/2})^2$ | J. P. Freidberg, *Plasma Physics and Fusion Energy* (Cambridge 2007), p. 538, **as quoted** in the MFE Formulary 2014 | Sec. 10.7(a) |
| Ohmic power $P_\Omega = 5.6\times10^{-2}R_0I^2/[(1 - 1.31\epsilon^{1/2} + 0.46\epsilon)a^2\kappa T_\mathrm{keV}^{3/2}]$ MW | Freidberg p. 539, as quoted there | Sec. 10.7(a) |
| $L_e = \mu_0R_0(\ln(8R_0/a) - 2)$, $L_i = \mu_0R_0\ell_i/2$ | Freidberg p. 281, as quoted there | Sec. 10.3 |
| ITER 400 MW inductive point: 75 mV flat-top loop voltage, 15 MA, $\langle T_e\rangle$ = 8.8 keV, $Z_\mathrm{eff}$ = 1.66, $\ell_i(3)$ = 0.84; 400 s burn with 30 V s available | ITER Final Design Report, Plant Description Document ch. 4 | Table 4.3.1-1 and text p. 8 |

I opened the NRL Formulary, the MFE Formulary, Fitzpatrick (2026) and the ITER FDR chapter.

**I did not open** Wesson or Freidberg. Their formulas and page numbers come from the MFE Formulary,
which cites them as refs. [26] and [8].

I looked for, but could not open:
- **Sauter, Angioni and Lin-Liu, Phys. Plasmas 6, 2834 (1999).** It is paywalled, and its
  conductivity coefficients are not reprinted in any open source I found. Its collisionality-dependent
  neoclassical conductivity is therefore **not** implemented.
- **Mikkelsen, Phys. Fluids B 1, 333 (1989).** I could not open its current-relaxation-time form,
  which includes elongation.

## Model and assumptions

- **Uniform electron temperature.** The resistivity is one number; there are no profiles.
- **Resistivity:**
  - $\eta_\perp = Z_\mathrm{eff}\,e^2 m_e^{1/2}\ln\Lambda / (6\sqrt2\,\pi^{3/2}\varepsilon_0^2 T_e^{3/2})$,
    which is NRL's $\tau_e$ written in SI;
  - $\eta_\parallel = 0.51\,\eta_\perp$.
  - **Linear in $Z_\mathrm{eff}$** (Wesson p. 72). Spitzer-Härm's $Z$-dependent factor $N(Z)$ would
    lower the resistivity by about 15 % at $Z = 2$, so linear $Z$ overestimates $\eta$ and
    underestimates $\tau_R$ for $Z_\mathrm{eff} > 1$.
- **Coulomb logarithm.** NRL p. 34 item (b) uses $23 - \ln(n_e^{1/2}ZT_e^{-3/2})$ below
  $10Z^2$ eV and $24 - \ln(n_e^{1/2}T_e^{-1})$ above it ($n_e$ in cm⁻³, $Z = Z_\mathrm{eff}$).
  The third branch, for electrons colder than $T_im_e/m_i$, is not used. `coulomb_logarithm`
  overrides the formula.
- **Diffusion times:**
  - `tau_R_s` $= \mu_0 a^2/\eta$: Fitzpatrick's definition (his Eq. 14), with no elongation. It is the
    longest of the common conventions, so a count of diffusion times in a pulse made with it is a
    lower bound (see the next points).
  - `tau_R_elongated_s` $= \mu_0\kappa a^2/\eta$ uses the area-equivalent radius $a\sqrt\kappa$.
    **This is my approximation, not from a source.** It is reported so that the reader sees how much
    elongation could matter. For $\kappa \ge 1$ it is the longer of the two, so dividing a pulse by
    it gives the more conservative count.
  - Fitzpatrick (Sec. 5.1) finds that profile effects make the shortest safe ramp time about
    $\tau_R/5$. My own derivation, not from a source: the slowest relaxation mode of a uniform cylinder at fixed
    total current decays with $\tau_R/j_{1,1}^2 = \tau_R/14.7$, where $j_{1,1}$ = 3.8317 is the
    first zero of $J_1$ (the boundary condition is $\delta B_\theta(a) = 0$). In
    practice, then, a plasma forgets its start in a fraction of $\tau_R$, and $\tau_R$ is an upper
    bound on the memory time.
- **Neoclassical options.** Both are Freidberg's collisionless, large-aspect-ratio estimates.
  Trapped electrons raise $\eta$, which **shortens** $\tau_R$. Warnings flag $r/R_0$ or $a/R_0$
  above 0.5.
- **Inductive drive:**
  - Uniform current over the cross-section $\pi a^2\kappa$, so the toroidal resistance is
    $R_p = 2\eta R_0/(a^2\kappa)$.
  - $V = R_pI$ and $P = VI$.
  - Set-up flux $L_pI$ with $L_p = \mu_0R_0(\ln(8R_0/a) - 2 + \ell_i/2)$: circular, large aspect
    ratio, no elongation in $L_p$. The resistive loss during ramp-up (the Ejima term) is not
    included.
  - Total flux $V t + L_p I$. With `available_flux_Vs` $\Psi$, the flat-top is $(\Psi - L_pI)/V$.
  - All current is assumed inductive. Bootstrap and wave-driven current, which a long-pulse device
    relies on, are **not** modelled, so the volt-seconds are what a transformer *alone* would need.

## Known answers (13 cases)

### What each case compares with

| Kind | Cases | What they show |
|---|---|---|
| A number printed in a publication | 1 (NRL $1.03\times10^{-6}$), 2 (Wesson's coefficient, as quoted), 5–7 (Fitzpatrick's 1865, 151, 430 s), 10 (Freidberg's ohmic-power formula, as quoted) | the instrument reproduces published numbers |
| A published formula, evaluated by my own separate script | 3, 4 (NRL Coulomb logarithm), 8 (scalings), 9 (neoclassical factor), 11 (inductive drive) | the code does what the formulas say; both sides are mine |
| A bracket | 12, 13 (ITER's 75 mV between the Spitzer and neoclassical limits) | a consistency check, **not a validation or a prediction** |

### Pre-registration

All of it is in this package, in `check/`:
- `pcd_cases.py` (with `pcd_ref.py`) wrote the expected values and tolerances before the
  instrument's code existed.
- `pcd_selftest.sha256` records each version's SHA-256 and UTC time; `pcd_selftest.v1.json` and
  `pcd_selftest.v2.json` are the earlier versions.
- `make_manifest.py` copies the cases into `instrument.json`; `refusals.json` and `refusals.py`
  hold and check the pre-registered refusals (see "Refusals").
- The selftest file was hashed then: SHA-256 `55682570…`, 2026-12-10 19:07 UTC.
- After the first admit I found that case 8's **name** cited NRL pp. 37–38 where the pages are 36–37.
  I corrected the name only. The v2 hash is `5f88cb95…` (19:16 UTC), and a script confirmed that
  every input and expectation is unchanged. No tolerance has changed.
- **v3, 2026-12-11:** cases 5–7's names cited Fitzpatrick's Eq. (15), the arXiv numbering; the
  journal numbers it (14). Names only (hash `b7f2c789…`); a script confirmed inputs and expectations
  unchanged. `pcd_ref.py` keeps its original docstring.
- Tolerances set on purpose, with reasons:
  - **Case 2, 1 %.** Wesson's printed $1.65\times10^{-9}$ is 0.8 % below the exact expression printed
    beside it, $0.51\,m_e^{1/2}e^2\ln\Lambda/(3\varepsilon_0^2(2\pi T_e)^{3/2})$, which gives
    $1.663\times10^{-9}$.
  - **Cases 5–7, 0.5 %.** Fitzpatrick prints integer seconds, and his $1/1.96$ differs from NRL's
    0.51 by 0.04 %.
    - SPARC's printed 151 s is 0.35 % below the formula with his stated inputs.
    - His $a = 0.57$ m is itself rounded, which is worth ±1.8 % in $\tau_R$.
  - **Case 10, 2 %.** Freidberg's coefficient 5.6e-2 has two figures and rests on Wesson's rounded
    $2.8\times10^{-8}\,\Omega\,\mathrm{m}$.

### Results (identical on macOS arm64 and Linux x86-64)

| # | Case | Source | Expected | Got | Pass |
|---|---|---|---|---|---|
| 1 | $\eta_\perp$ at 100 eV, $Z = 1$, $\ln\Lambda = 10$ | NRL p. 29 | $1.03\times10^{-6}\,\Omega\,\mathrm{m}$ ± 0.5 % | $1.03136\times10^{-6}$ | ✓ |
| 2 | $\eta_\parallel$ at 1 keV, $\ln\Lambda = 17$ | Wesson p. 71 via MFE | $2.805\times10^{-8}$ ± 1 % | $2.82768\times10^{-8}$ (+0.81 %) | ✓ |
| 3 | $\ln\Lambda$ at 1 keV, $10^{19}\,\mathrm{m^{-3}}$ (hot branch) | NRL p. 34 | 15.94095217 (closed form) | 15.94095217 | ✓ |
| 4 | $\ln\Lambda$ at 5 eV, $10^{19}\,\mathrm{m^{-3}}$ (cold branch) | NRL p. 34 | 10.44735376 | 10.44735376 | ✓ |
| 5 | $\tau_R$, ITER ($a$ = 2.0 m) | Fitzpatrick 2026 | 1865 s ± 0.5 % | 1865.58 s | ✓ |
| 6 | $\tau_R$, SPARC ($a$ = 0.57 m) | same | 151 s ± 0.5 % | 151.53 s | ✓ |
| 7 | $\tau_R$, JET ($a$ = 0.96 m) | same | 430 s ± 0.5 % | 429.83 s | ✓ |
| 8 | Scalings at 4 keV, $5\times10^{19}$, $Z$ = 1.5, $a$ = 0.3, $\kappa$ = 1.5, 100 s: 7 readings | NRL pp. 29, 34, 36–37 | closed form, $10^{-9}$ | all match ($\tau_R$ = 21.9479 s) | ✓ |
| 9 | Local neoclassical factor at $r/R_0$ = 1/4 | Freidberg p. 538 | 4 | 4.0 | ✓ |
| 10 | Ohmic power, ITER-like, volume-averaged neoclassical | Freidberg p. 539 | 1.0883 MW ± 2 % | 1.0991 MW (+0.99 %) | ✓ |
| 11 | Inductive drive closed form: $R_p$, $V$, $L_e$, $L_i$, fluxes, flat-top limit | Freidberg p. 281 | closed form, $10^{-9}$ | all match | ✓ |
| 12 | ITER: flat Spitzer $V_\mathrm{loop}$ below the published 75 mV | ITER FDR Table 4.3.1-1 | ≤ 0.075 V | 0.0491 V | ✓ |
| 13 | ITER: volume-averaged neoclassical $V_\mathrm{loop}$ above 75 mV | same | ≥ 0.075 V | 0.1213 V | ✓ |

Cases 12–13 bracket a published machine value between the two resistivity limits. The real ITER
value lies between them because:
- part of the 15 MA is bootstrap and beam-driven current;
- the profiles are peaked;
- the plasma is not fully collisionless.

The bracket is a consistency check, not a prediction.

## Limits, refusals and warnings

| Input | Refused | Warned |
|---|---|---|
| `electron_temperature_keV` | outside 0.001–100 keV | — |
| `electron_density_m3` | outside $10^{14}$–$10^{26}$ | — |
| `Z_eff` | outside 1–10 | — |
| `coulomb_logarithm` (input) | outside 2–40 | below 10, since corrections are $O(1/\ln\Lambda)$ (NRL p. 34) |
| `coulomb_logarithm` (computed) | below 2 | below 10 |
| `minor_radius_m` | outside 1 mm–20 m | — |
| `elongation` | outside 1–3 | — |
| `major_radius_m` | not above the minor radius | — |
| `neoclassical` | an option without its needed radii, a local radius outside the plasma, or `local` above $r/R_0 = 0.5$ (factor 11.7; it diverges at 1) | always stated as a collisionless estimate; `volume_average` flagged when $a/R_0$ > 0.5 |
| `plasma_current_MA` | above 30 MA | — (see "Hostile inputs") |
| `internal_inductance` | outside 0.3–3 | — |
| `available_flux_Vs` | — | when it does not even cover $L_pI$ |

Standing assumptions are stated in the `model` output, not as warnings: fully inductive drive, and
neoclassical options as collisionless estimates. `warnings` is reserved for things the caller should
act on.

### Refusals

The kernel admits an instrument only on known answers that finish, so refusals are pre-registered in
`check/refusals.json`: the local neoclassical factor at $r/R_0$ = 0.999 and 0.6 must be refused, and at
exactly 0.5 accepted. `check/refusals.py commands` prints their `invntr run` lines; afterwards
`check/refusals.py check lab/journal.jsonl` checks the outcomes. A Rust unit test covers the same.

## Hostile inputs (outside review, 2026-12-11)

- **Fixed:** `neoclassical = local` at $r/R_0$ = 0.999 returned a factor of $4\times10^{6}$ with only
  an "indicative" warning. It is now refused above $r/R_0 = 0.5$.
- **Stays, and why:** `plasma_current_MA = 15` typed for 15 kA is accepted (8.3 V, 94,000 V s). A
  typed number carries no unit, and nothing the instrument takes can tell 15 MA from 15 kA: the
  edge safety factor that would expose it needs the toroidal field, which is not an input, and a
  current-density limit would be a number of my own choosing, not a sourced one. The description now
  gives the scale ("$15\,\mathrm{kA}$ is $0.015$"), and a referenced value with a declared unit is
  converted by the kernel.
- The diffusion time and the volt-seconds are for **thermal** electrons. Fast or runaway electrons,
  which RF current drive can make, carry current with less resistance; they are not modelled.

## Agreement between machines

`replay_rel_tol` is $10^{-9}$, and all maths goes through `libm` 0.2.15 (`log`, `sqrt`, `pow`). No
reading crosses zero. Verified with `invntr admit`, then `invntr challenge --seed=7 --count=8` on each
machine, then `invntr agree`, on:
- macOS arm64 (kernel 0.2.2);
- Linux x86-64 (kernel 0.2.2, rustc 1.99.1).

Repeated on 2026-12-11 after the local-factor refusal (v3), from source with a clean build on each
machine: admit (13 known answers), the same challenge seed, the pre-registered refusals
(`check/refusals.py`, all as expected on both) and an example run. `invntr agree` between the two
journals: every run made on both machines agreed.

## What it does not cover

- Temperature and current profiles.
- Bootstrap current, current drive, and the Ejima ramp-up loss.
- Shaped (non-circular) inductance.
- Collisionality-dependent neoclassical conductivity (Sauter 1999; Redl et al. 2021).
- Runaway electrons.
- The full Spitzer-Härm $Z$-dependence.
- Electron temperatures below $T_im_e/m_i$.

## What I could not verify

- **Wesson and Freidberg pages.** These are taken from the MFE Formulary's citations; I did not open
  the books.
- **A sourced elongation factor for the diffusion time.** I could not open Mikkelsen (1989), so
  `tau_R_elongated_s` is labelled as this instrument's approximation.
- **Sauter's neoclassical coefficients.** I did not obtain them, so they are not used.

## Licence

MIT OR Apache-2.0. Written from the published formulas above. No code was read or copied from any
plasma library. Dependencies: `serde_json` and `libm` (both MIT/Apache-2.0).
