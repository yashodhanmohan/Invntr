# `qsar_ridge`: ridge regression for small QSAR and ADMET data sets

## The model

$y = b_0 + \sum_j w_j z_j$, where $z_j = (x_j - \bar x_j)/s_j$ is the descriptor standardised by the
training mean and the **population** standard deviation (divide by $n$).

- The intercept is not penalised.
- The penalty is $\alpha\lVert w\rVert^2$ on the standardised coefficients.
- Because the standardised columns have mean 0, $b_0 = \bar y$ and
  $w = (Z^\top Z + \alpha I)^{-1} Z^\top (y - \bar y)$.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

Issue #6 found three defects in 0.1.2.

1. **Leakage in leave-one-out.**
   - 0.1.2 standardised the descriptors once, on all $n$ rows, then used the hat-matrix shortcut
     $e_i/(1-h_{ii})$. The held-out row's descriptors therefore shaped the scaling, and so the
     penalty, of the model that predicted it.
   - 0.2.0 refits $n$ times. Each fold standardises with its own $n-1$ rows.
   - $Q^2_\mathrm{LOO}$ and $\mathrm{RMSE}_\mathrm{LOO}$ change. On known answer 3 they go from
     0.795 to 0.911. The direction depends on the data; it is not always upward.
   - With a tiny $\alpha$ the two conventions agree, because unpenalised least squares does not
     depend on the scaling.
2. **Leverage.**
   - 0.1.2 compared the **ridge** hat value against $h^* = 3p'/n$, which is defined for the
     ordinary least-squares hat matrix. Ridge leverages are smaller, so points passed as
     "in domain" that should not have (known answer 4: 0.712 against the true 0.786, with
     $h^* = 0.75$).
   - 0.2.0 uses the least-squares leverage $h = 1/n + z (Z^\top Z)^{-1} z^\top$ over the
     non-constant descriptors.
   - It gives no leverage (`null`, with a warning) when there are not more rows than parameters, or
     when the descriptors are collinear.
3. **Ill-conditioning.**
   - 0.1.2 used Gaussian elimination with an absolute pivot test of $10^{-14}$, and silently raised
     $\alpha \le 0$ to $10^{-12}$.
   - 0.2.0 refuses $\alpha \le 0$.
   - It computes the condition number of $Z^\top Z + \alpha I$ (eigenvalues by Jacobi; new reading
     `condition_number`).
   - It refuses above $10^{10}$, where about ten of a double's sixteen digits are gone, in the full
     fit or in any fold. Exactly duplicated descriptors are still accepted when $\alpha$ is large
     enough: ridge then splits the weight between them, which is well defined.

Also changed:

- **Constant `train_y` is refused.** 0.1.2 reported $R^2 = Q^2 = 1$.
- **A constant descriptor column** is named in `warnings` and gets weight 0 (as before, but now
  said). A candidate that differs in such a column is out of domain (`in_domain: false`,
  `leverage: null`): the model has never seen that descriptor vary.
- **New readings:** `condition_number`, `intercept`, `coefficients_standardised`, `warnings`.

$R^2$, the predictions and the coefficients are unchanged for a given $\alpha$: the full-data fit is
the same model. The LOO readings and `in_domain` change meaning, so this is a minor bump:
0.1.2 → 0.2.0.

The parked fixer work in the stash had two hunks for this file:

- **Refuse $\alpha \le 0$:** taken as written.
- **Refuse a leave-one-out row with $1 - h_{ii} < 10^{-6}$** instead of clamping the divisor:
  right for the shortcut, but moot once the shortcut is gone. A fold that cannot be fitted is now
  refused by the conditioning check.

## Known answers (5 cases)

They were registered before the new code ran. Cases 3, 4 and 5 failed on the 0.1.2 binary:

- Case 3: $Q^2$ 0.795136 against 0.911059.
- Case 4: leverage 0.712 and `in_domain` true.
- Case 5: no `condition_number`.

Cases 1 and 2 pass on both versions. Expected values for cases 2–5 come from a separate script in
exact rational arithmetic (Python `fractions`), which does not use this program. It applies the
one-descriptor closed form: the slope in original units is $(S_{xy}/S_{xx})\,n/(n+\alpha)$, from
$\sum z^2 = n$.

Data for cases 2–4: $x$ = 0, 1, 2, 3, 4, 5, 6, 20 (one high-leverage row) and
$y$ = 1, 2.5, 2, 4.5, 4, 6.5, 6, 15, with $\alpha = 1$.

1. **Exact linear relation** $y = 2x_1 - 3x_2 + 5$ with $\alpha = 10^{-6}$: $R^2 = Q^2 = 1$, and
   the prediction at (3, 1) is 8. Kept from 0.1.2.
2. **Closed form:** $R^2 = 0.95500703488286$; the prediction at $x = 18.75$ is 13.458305518469.
3. **LOO with per-fold standardisation:** $Q^2 = 0.91105863095007$,
   $\mathrm{RMSE} = 1.2272314415221$. Standardising once would give 0.79513564188094, so the case
   separates the two conventions by 0.116, against a tolerance of $10^{-9}$ relative.
4. **Least-squares leverage** $1/n + (x-\bar x)^2/S_{xx}$ at $x = 18.75$: 0.78593680462839. That is
   above $h^* = 6/8 = 0.75$, so it is out of domain. The ridge value, 0.71249938189191, would have
   passed. $x = 3$ is in domain.
5. **Condition number** for two descriptors with correlation $r$:
   $(n(1+r)+\alpha)/(n(1-r)+\alpha) = 11.406189797984$ ($n = 6$, $\alpha = 1$). The derivation:
   $Z^\top Z = n\,\mathrm{corr}$ for population-standardised columns.

Refusals were checked by direct runs, which a selftest cannot express:

- $\alpha = 0$.
- Constant $y$.
- Duplicated descriptors with $\alpha = 10^{-12}$: condition number $10^{13}$, refused.
- With $\alpha = 10^{-9}$ the same descriptors give $10^{10}$ and are accepted, with leverage `null`.
- 15 descriptors × 30 rows ($\alpha = 0.5$): runs in 0.02 s, condition number 18.3, and gives
  identical outputs on macOS arm64 and Linux x86-64.

## Sources

- **Ridge regression:** A. E. Hoerl and R. W. Kennard, Technometrics 12 (1970) 55–67. The model
  form and the unpenalised intercept are the textbook ones.
- **Leverage applicability domain**, $h^* = 3p'/n$ on the least-squares hat matrix: the "Williams
  plot" convention as given by P. Gramatica, QSAR Comb. Sci. 26 (2007) 694–701, and A. Tropsha,
  P. Gramatica and V. K. Gombar, QSAR Comb. Sci. 22 (2003) 69–77. **Neither was re-opened for this
  version.** The threshold is quoted as widely used, and a second witness should check it against
  the papers.
- No code was read from scikit-learn or any other implementation.

## What it does not cover

- Choosing $\alpha$ (no inner cross-validation).
- Y-randomisation.
- External test sets.
- Descriptor calculation: bring your own descriptors.
