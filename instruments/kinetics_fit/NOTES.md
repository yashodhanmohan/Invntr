# `kinetics_fit`: Michaelis-Menten and dose-response fits

The instrument fits one of two curves by least squares:

- **`michaelis_menten`:** $v = V_{max}\,s/(K_m + s)$, with $K_m > 0$.
- **`hill_ic50`:** $y = \text{bottom} + (\text{top} - \text{bottom})/(1 + (x/\mathrm{IC_{50}})^h)$,
  fitted in $\log_{10}\mathrm{IC_{50}}$. `top` is the response at zero dose and `bottom` at high
  dose, so a falling (inhibition) curve has top > bottom and a rising (agonist) curve top < bottom;
  the slope $h$ is always reported above 0. With `substrate_conc` and `km_substrate` it also gives
  the Cheng-Prusoff $K_i = \mathrm{IC_{50}}/(1 + [S]/K_m)$, which holds for a competitive
  inhibitor only.

The fitter is Levenberg-Marquardt with exact derivatives and Marquardt's scaling. It reports a
result only when the fit has **converged**: every column of the Jacobian is orthogonal to the
residuals, $|J_k \cdot r| \le 10^{-9} |J_k|\,|r|$ (or below the rounding floor of that product,
or the residuals are zero to rounding). When no step lowers the sum of squares any more, it
accepts the looser $|J_k \cdot r| \le 9.5 \times 10^{-7} |J_k|\,|r|$: the sum of squares in double
precision cannot resolve a move $e$ smaller than $|Je|^2 \approx \varepsilon |r|^2$, so at its
floating-point minimum $|J_k \cdot r| \lesssim \sqrt{\varepsilon}\,|J_k|\,|r| \approx 1.5 \times 10^{-8} |J_k|\,|r|$.
Otherwise it refuses and says why. $R^2 = 1 - SS_{res}/SS_{tot}$;
RMSE $= \sqrt{SS_{res}/n}$ (divided by $n$, not $n - p$).

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Exact derivatives and a real convergence test.** 0.1.2 used finite-difference derivatives
  and stopped when one step improved the sum of squares by less than $10^{-14}$; its parameters
  were good to about $10^{-8}$. On the two noisy known answers 0.1.2 gives $K_m$ = 2.0000000068
  and $\mathrm{IC_{50}}$ = 2.0000000098 against exact 2 (known answers 4 and 7). 0.2.0 agrees to
  about $10^{-11}$, and with NIST's certified Misra1d values to $4 \times 10^{-11}$.
- **No hidden clamps.** 0.1.2 limited the Hill slope to 0.1-10 and $\log_{10}\mathrm{IC_{50}}$
  to ±15 inside the curve, but reported the unclamped values. A fit that ran into a limit reported
  numbers that did not describe the curve it fitted. Flat data gave a slope of −76.9 and an
  $\mathrm{IC_{50}}$ of $1.1 \times 10^{15}$. 0.2.0 has no limits. A negative slope is reported as
  the same curve with top and bottom swapped. A fit that does not converge is refused.
- **Refused, where 0.1.2 gave a number:**
  - every y the same: 0.1.2 gave $R^2 = 1$ for a constant;
  - fewer points than parameters + 1: 0.1.2 fitted 4 parameters to 3 points with $R^2 = 1$;
  - a negative concentration;
  - only one of `substrate_conc` and `km_substrate` (0.1.2 silently gave no $K_i$), and either
    of them with `michaelis_menten`;
  - a fit that does not converge, for example Michaelis-Menten on falling velocities. 0.1.2
    reported $K_m = 2.8 \times 10^{-8}$ and $R^2 = -0.0009$ there.
- **New outputs:** `top`, `bottom` (given before but not declared), `converged` (always true
  when a result is given), `iterations`, `warnings`. A warning is given when $K_m$ or
  $\mathrm{IC_{50}}$ lies outside the measured concentrations.
- **A sweep of noisy data against 0.1.2** (seeded random curves, 6-12 points, 5-20 % scatter,
  some with x = 0; two seeds of 200 sets per model):
  - Michaelis-Menten: 400 of 400 fitted by both; parameters agree with 0.1.2 within
    $9 \times 10^{-7}$ relative.
  - 4PL: 319 of 400 fitted by both. In 116 of them the parameters differ by more than $10^{-4}$:
    0.2.0's fit has the higher $R^2$ in 110 and the same $R^2$ (within $10^{-9}$) in 6; 0.1.2
    never had the better fit. 0.1.2 often stopped on its clamps, for example $\mathrm{IC_{50}} = 5.8 \times
    10^{78}$ at $R^2 = 0.397$ where 0.2.0 finds $R^2 = 0.928$.
  - 4PL: 81 of 400 refused by 0.2.0 ("did not converge"), all fitted by 0.1.2. Six inspected by
    hand were curves whose best fit runs off to a limit: a slope growing without bound (no point
    in the transition) or a plateau running to $\pm 10^5$ (the data show only one side of a
    shallow curve). 0.1.2 reported clamped numbers there (slope 10.97 to 11.9 against a clamp of
    10, $\mathrm{IC_{50}} = 10^{-15}$).
  - The sweep script is not kept in the repository (it launches both programs); the rule it
    checked is in the paragraph above.

## What a second witness should check

1. **A published dose-response fit.** Misra1d (NIST StRD) checks the Michaelis-Menten path
   against certified values. The 4PL path has no published certified answer here: its known
   answers are exact curves and a constructed optimum. A witness should compare with a reference
   4PL fit of real assay data (for example, from a published $\mathrm{IC_{50}}$ table with raw
   points).
2. **Local, not global.** Levenberg-Marquardt finds a local minimum from its start: $V_{max}$ =
   the largest y and $K_m$ = the median x; for 4PL, top and bottom from the responses at the
   lowest and highest dose, $\mathrm{IC_{50}}$ = the median x, slope 1. Data with two plateaus or
   a bell shape can converge to the wrong minimum without warning.
3. **No uncertainties.** There are no standard errors or confidence intervals. For Misra1d the
   NIST standard deviation of $V_{max}$ is 3.6 (0.8 %), large because the data stop at 23 % of
   $K_m$; the instrument only warns that $K_m$ lies above the data.
4. **Weighting.** Every point has the same weight. Velocities with errors proportional to their
   size need weighted fits, which this instrument does not do.
5. **Cheng-Prusoff.** $K_i$ assumes competitive inhibition and an $\mathrm{IC_{50}}$ measured at
   steady state; the instrument cannot check either.

## Known answers (7 cases)

Cases 3-7 were fixed before the 0.2.0 code ran, by `check/expected.py` (mpmath, 50 digits).
Cases 4 and 7 build data with a known optimum: residuals orthogonal to every Jacobian column at
the chosen parameters (the first-order condition), with the Hessian
$J^TJ - \sum r_i \nabla^2 f_i$ checked positive definite, so the chosen parameters are a strict
local minimum. On the 0.1.2 binary cases 4 and 7 fail (errors near $10^{-8}$ against tolerances of
$10^{-9}$); the others pass.

1. Exact Michaelis-Menten, $V_{max} = 100$, $K_m = 5$ (data rounded to 9 decimals; kept from 0.1.2).
2. Exact 4PL, $\mathrm{IC_{50}} = 10$, slope 1, $[S] = K_m$: $K_i = 5$ (kept).
3. NIST StRD Misra1d: $V_{max} = b_1 = 437.36970754$, $K_m = 1/b_2 = 3308.2650159$, RMSE
   $= \sqrt{RSS/14}$.
4. Michaelis-Menten $V_{max} = 10$, $K_m = 2$ with orthogonal residuals: $R^2 = 0.9957848457735$.
5. Exact 4PL, top 90, bottom 10, $\mathrm{IC_{50}} = 3$, slope 2; $K_i = 3/(1 + 30/10) = 0.75$.
6. A rising curve from 5 to 100, $\mathrm{EC_{50}} = 4$, slope 1.5: top 5, bottom 100.
7. 4PL top 100, bottom 0, $\mathrm{IC_{50}} = 2$, slope 1 with orthogonal residuals:
   $R^2 = 0.99902834349083$.

## Sources

- NIST Statistical Reference Datasets, nonlinear regression, Misra1d:
  https://www.itl.nist.gov/div898/strd/nls/data/LINKS/DATA/Misra1d.dat (downloaded 11 December
  2026; data, certified values and residual sum of squares).
- Levenberg-Marquardt with Marquardt's scaling (D. W. Marquardt, J. SIAM 11 (1963) 431),
  Michaelis-Menten, the four-parameter logistic and Cheng-Prusoff (Y. Cheng and W. H. Prusoff,
  Biochem. Pharmacol. 22 (1973) 3099): textbook, recalled, not re-opened.
- No code was read from any other implementation.
