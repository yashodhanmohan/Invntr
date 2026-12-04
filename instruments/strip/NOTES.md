# strip 0.3.0: notes for the master (W1)

Run ids for HV-1 are in the W1 final report (agent lab `lab/agents/strip`). They are not here
because this file is part of the admission hash.

## Read first: one reading changed meaning under the same name

`cases.*.energy_barrier_from_lower`, `energy_barrier_from_upper` and `energy_barrier_mJ` now give
the **barrier along the pushed path**, equal to the new `path_barrier_*` readings. Up to 0.2.0
they gave the energy of the S-shaped state found from an antisymmetric guess. The pushed mass
does not pass that state. Its energy is now `other_state_energy_above_lower` (and `_mJ`).

For HV-1 (r0550's inputs) the old name now reads 0.168 mJ where it used to read 1.307 mJ.
No code in `tests/`, `tools/`, `src/`, `crates/`, `examples/`, `docs/`, `designs/` or another
instrument reads these names (grep). `instruments/dynamics/NOTES.md` item 3 names
`energy_barrier_mJ` in prose: the defect it describes is what this fixes.

## What changed

1. **The force-deflection path runs on both sides of every stable state.** It is one continuous
   branch from a margin below the lowest stable state, through every stable state, to a margin
   above the highest.
   - Input `margin` sets the distance, as a fraction of that state's deflection (default 0.5).
     `margin_d_over_L` gives it as an absolute d/L instead.
   - Input `force_cap` sets where a branch stops (F L²/EI). The default is 5 × rest stiffness ×
     margin.
   - `cases.*.curve` reports where each end stopped and why:
     - `margin reached`
     - `force cap reached`
     - `nearly taut: tension above the cap`
     - `fold: the deflection turns back here` (the curve is cut at the fold, so it stays
       single-valued, which `dynamics` needs). A backward step is first retried with
       quarter-length steps, down to 1e-5, so a corrector jumping to a nearby branch is not
       taken for a fold.
     - `continuation failed`
   - It also reports how far past each state the data goes (d/L and mm), and whether the path
     reaches the upper state.
2. **The outward side is short by nature, not by choice.** An inextensible strip pushed at its
   middle cannot pass d = ½·√(1−(1−δ)²)·L, where it is pulled straight. For HV-1 that is about
   3.5 mm against a rest of 2.70 mm. For a flat clamped strip at small δ, the taut limit is only
   about 11 % beyond rest (π/(2√2) ≈ 1.11 times the rest deflection).
   - So with the default margin, the outward end is set by the force cap (HV-1: 0.585 mm past
     rest, at 2.8 N) or by the tension cap. It is not set by the margin.
   - `dynamics`' wish for ±1.5 mm (its NOTES, item 1) is beyond the taut limit, so no data can
     give it. HV-1's swing needs 0.23 mm outward, and the curve has 0.585 mm.
3. **SI.** `curves.csv` gains the columns `case`, `deflection_m`, `force_N` and `energy_J`. They
   come after the original four columns, which are unchanged; the SI columns are empty without
   sizes.
   - New readings: `length_m`, `mass_kg` and `EI_Nm2` (that one already existed).
   - Per case, in SI: the curve's ends (`from_m`, `to_m`, `end_*.force_N`), the distance past
     each state in mm, and barriers in mJ.
   - A chain now needs no inputs from the strip run:
     `curve=@R/curves.csv curve_EI_Nm2=@R:EI_Nm2 curve_length_m=@R:length_m`, or
     `curve_x=deflection_m curve_force=force_N` with no scaling.
4. **Barrier along the pushed path.** The energy of the path peaks where its force crosses zero,
   because dU/dd = F. That point is itself a resting state of the free strip.
   - It is refined exactly (Newton with the force held at zero) and reported as
     `cases.*.path_saddle`: deflection, energy, axial force, slope at the loaded point,
     inflections, stability eigenvalues, and `same_as_state` (an index into `states`, or null).
   - `path_barrier_from_lower` and `path_barrier_from_upper` are its energy above each state.
   - `curve_energy_peak_above_lower` is the same barrier read from the curve's own energy column.
     The two agree to 1e-4 on HV-1.
   - These readings, and the snap forces, are given only when the path runs from the lower state
     to the upper one and the refined top lies strictly between them with at least one unstable
     direction. Otherwise they are null, and `path_barrier_note` says why. Seen at δ = 1e-5 with
     imperfection 0.01°, where the continuation fails a step from the lower state, and at
     imperfection 0 (old admission case 1), where the symmetric path folds before the upper
     state.
   - `pushed_path_passes_s_state` says whether the path saddle is the state found from the
     antisymmetric guess.
   - `states[*].energy_above_lower` is given for every state.
5. **What the S-shaped state is.** Both it and the path saddle are S-shaped: three inflections,
   one unstable direction each. They are the two signs of the first antisymmetric mode.
   - In a flat strip they are mirror images with equal energy, and the pushed path crosses one of
     them. Evidence (δ = 1e-4, imperfection 1e-3°): axial loads 80.794 and 80.732, which are
     80.763 ± 0.031, and middle slopes +1.4291° and −1.4289°.
   - Tilting both clamps the same way splits the pair. The S with the middle slope opposite to the
     clamps' tilt goes up in energy; the other goes down. For HV-1 the guess-found S has a middle
     slope of +14.6°, 3.19 N axial and 1.307 mJ above rest. The path saddle has −13.1°, 1.94 N
     and 0.168 mJ.
   - The pushed path does not pass the guess-found state.
6. **A real stability check.** `states[*].stability_eigenvalue` is the smallest eigenvalue of the
   second variation of the energy, with the ends clamped, the end shortening held and no load.
   `unstable_directions` counts the negative eigenvalues; `lowest_eigenvalues` gives three.
   `stable` is now `stability_eigenvalue > 0`.
   - The old test (a first-mode guess with positive push stiffness) is kept as
     `stable_by_old_test`, beside `push_stiffness_positive`.
   - `stability_tests_disagree_on_states` lists any state where the two tests differ. None
     differed in the configurations I ran (bidirectional 0°/6°, β 3°, unidirectional 5°/20°,
     δ 1e-4 to 6.8 %).
   - `all_states` (top level) lists every state and path saddle for the window's table.
7. **A pre-existing bug fixed.** `solve_at` refused converged solutions when round-off stalled
   Newton at about 1e-9, which happened at the lower state of a nearly flat strip with a tiny
   imperfection. That state's push stiffness used to come out as null. It now accepts a last
   Newton step below 1e-9 × scale, and logs it.
8. **Flat copies for the window.** It looks table cells up by plain key, so
   `curve_from_d_over_L`, `curve_to_d_over_L`, `curve_end_below`, `curve_end_above` and
   `curve_beyond_*_state_mm` repeat the `curve` fields at case level.

## The derivations behind the new admission cases

Notation: L = 1, θ(s) is the tangent angle, δ = Δl/L, U = ½∫θ'² ds, and P is the axial
compression (`axial_force`, P L²/EI).

**Second variation.** The constraints are θ(0) = θL, θ(1) = θR, ∫cos θ = 1 − δ and ∫sin θ = 0.
The Lagrangian is ½∫θ'² + μ₁(∫cos θ − 1 + δ) + μ₂∫sin θ. Matching its Euler–Lagrange equation
with `run.py`'s residual (θ'' − p sin θ + v cos θ = 0) gives μ₁ = −p and μ₂ = −v. Then

  δ²L[η] = ∫η'² + ∫(p cos θ + v sin θ) η²

on η(0) = η(1) = 0 with ∫sin θ η = ∫cos θ η = 0. This is Maddocks' constrained second variation
(J. H. Maddocks, "Stability and folds", Arch. Rational Mech. Anal. 99 (1987); cited from recall,
not re-read. The derivation above stands on its own and is checked by the admission cases).

Discretely, the residual is −1/H times the gradient of the discrete energy, so the Hessian is
−H × `jac()`'s interior θ–θ block, and the constraint gradients are its rows N+1 and N+2.
`run.py` projects onto their null space (QR) and reports the eigenvalues of
Zᵀ K Z / H ≈ δ²L / ∫η².

**Flat strip, Euler state (small δ).** Here θ ≈ ε sin 2πs and P = 4π². The admissible η satisfy
∫η = 0 and ∫η sin 2πs = 0. The eigenproblem is −η'' − 4π²η = μη + c₁ + c₂ sin 2πs.
- Odd-in-s modes sin 2nπs (n ≥ 2) give μ = 4n²π² − 4π² ≥ 12π².
- Even modes need ∫η = 0. That gives η = cos k(s−½) − cos(k/2) with tan(k/2) = k/2, so
  k = 8.98682 and μ = k² − 4π² = 80.7629 − 39.4784 = 41.2845.
- The smallest is 41.2845, so the state is stable.

**Flat strip, S state.** P = k² = 80.7629. Now sin 2πs is admissible and gives
μ = 4π² − k² = −41.2845. That is the only negative eigenvalue (the next are 16π² − k² and
15.45² − k², both positive): one unstable direction.

**Barrier in the small-deflection limit.** Linearised, θ'' + Pθ = v with ∫θ = 0, so
∫θ'² = P∫θ² = 2Pδ and U = Pδ for any buckled mode. The pushed path crosses the S mode, so the
barrier is (k² − 4π²)δ = 41.2845 δ, to leading order in δ.
- Measured at δ = 1e-4 it is 40.657 δ at imperfection 0.01°, 41.220 δ at 1e-3° and 41.264 δ at
  3e-4°: linear in the imperfection. The admission case uses 1e-3° with a 0.5 % tolerance.
- With imperfection 0 the path can stay mirror-symmetric, and the continuation then takes a route
  that depends on step size. No admission case relies on that route. Before the fold retry
  existed, I saw it cross the 6π mode (P = 355). Now it stops at a fold before the upper state,
  and the barrier readings are null.
- At 1e-4° one run took the second antisymmetric mode (P = 238.7). Imperfections that small are
  too close to the bifurcation for pseudo-arclength steps to choose reliably.

**Curve checks.**
- U(d) − U(d₀) = ∫F dd. The end shortening is held, so the axial force does no work. The check
  integrates a cubic spline through the force column. Measured error is 1e-7 to 5e-6 of the
  energy range.
- F(−d) = −F(d) for a strip symmetric about its plane or about its middle point (parallel ends),
  pushed at the middle. The check interpolates linearly between path points, which puts its
  floor at about 2e-4.

## Admission cases (4 cases, 35 checks, all pass)

1. Old case 1 (flat, δ 1e-4, imperfection 0) plus the stability checks:
   - Euler states 41.2847 against 41.2845.
   - S state −41.278 against −41.2845, with one unstable direction.
   - `stable` true and false where expected.
2. Old case 2 (exact elastica, k = sin 15°) plus:
   - oddness 6e-6;
   - energy = ∫F to 5e-6 (limit 5e-5: the trapezoid rule would give 3e-5 to 7e-4);
   - the path reaches the upper state;
   - every stable state's eigenvalue is above 0.
3. Old case 3 (rest stress) plus EI = E w t³/12 and `length_m` as readings.
4. New: flat, δ 1e-4, imperfection 1e-3°.
   - Path barrier from lower and from upper, and the curve's energy peak: 41.22e-4 against
     41.2845e-4.
   - Path saddle axial load 80.732 against 80.763.
   - Its eigenvalue −41.25 against −41.28, with one unstable direction.
   - Oddness and energy = ∫F; the path reaches the upper state.
   - With `margin` 0.05 both ends stop at the margin: 3.206e-4 and 3.191e-4 past the states,
     against 3.183e-4.

The old checks still pass with their old tolerances.

## What it makes stale

Every run of `strip` 0.2.0 or older, and anything fed by one. `bench stale` flags them. In the
main lab that includes r0550 and the HV-1 study's strip runs.

What changes in those runs:
- `energy_barrier_*` changes meaning, and its value drops.
- `curves.csv` gains rows beyond the outermost states, and SI columns.
- `stable` now comes from the eigenvalue. No state I ran changed its verdict.

Results that are otherwise the same for r0550's inputs: resting states, stiffness, frequency,
stresses. Snap forces move by 1e-4 (more path points).

`dynamics` runs on r0550's curve (main lab r0847-r0851) are not flagged by file lineage if they
used an imported copy. Their answers are what moves most: see the next section.

## HV-1 on the new curve (my lab; run ids in the final report)

`strip` with r0550's inputs: states, stiffness and frequency are unchanged (412.50 N/m,
25.013 Hz). The curve runs 0.585 mm past each resting state (force cap, 2.8 N).

Barriers:
- along the path, 0.16810 mJ;
- the curve's energy column, 0.16809 mJ;
- `dynamics`' own figure, 0.1635 mJ after its tune scale of 0.9725 (that is 0.16810 × 0.9725).

Stability eigenvalues:
- Both Euler states: +32.12, stable.
- The S state from the guess: −60.46, one unstable direction.
- The path saddle: −21.52, one unstable direction.

`dynamics` Q1a and Q1b (2.8 mm/s RMS at 24.667 Hz, tuned to 24.667 Hz, ideal matched transducer):
- **52.3 µW from both extension rules**, identical, because no time is spent outside the data.
- Swing −0.229 mm to +0.350 mm about rest; outward data reaches −0.585 mm.
- On the old curve the same questions gave 28 µW (quadratic) and 18 µW (linear). Both
  extrapolations under-predicted the outward stiffening: at 0.24 mm outward the strip needs
  0.19 N, where its rest stiffness alone would give 0.10 N. That hardening offsets part of the
  inward softening.
- The same run at 1200 nodes gives 52.34 µW.
- This is still below the linear estimate (254 µW) and still uses an ideal transducer. The real
  PVDF-patch figure (about 3 µW, main lab r0851) was also run on the extrapolated curve and
  should be redone (Q3a).

## Limits

- **Inextensible.** Near the taut limit a real strip stretches. For HV-1 the tension at the cap
  is about 8 N against EA ≈ 1.5e8 N, so it is still negligible there.
- **One branch.** The curve follows the branch continuously from the lowest stable state. A
  stable state on another branch is listed in `states` but not on the curve (see
  `curve.stable_states_on_path`). A fold ends the curve: what lies past it is not written.
- **Very shallow strips can fail to continue.** At δ = 1e-5 with the default imperfection,
  the continuation fails within a step of the lower state, so the curve is a few points long
  and no barrier is given. The end reasons say so. I did not find the cause.
- **Near-perfect symmetry is fragile.** With imperfection 0, or below about 3e-4° at δ = 1e-4,
  the route the continuation takes through the symmetric bifurcation depends on step size. The
  default of 0.01° is safe. It biases the barrier by about 1.5 % at δ = 1e-4, and less at larger δ
  relative to the buckled slope.
- **The force cap is a stopping rule, not physics.** Raise `force_cap` or `margin_d_over_L` for
  more outward data. Steps get dense near taut (about 1000 points), and runs get slower.
- **`oddness_mismatch` means nothing for a strip that is not symmetric** (unidirectional
  configurations, β ≠ 0). Read it only for symmetric ones.
- **The stability check is for the free strip at rest (no load).** It does not say which states
  along the curve are stable under force control.
- **Not done** (`dynamics`' NOTES items 4 and 5, partly):
  - No curvature profile per unit deflection, so a patch's force factor is still assumed.
  - No laminated patch.
  - A `case` column was added; there is still one file for all cases.

## Line for `BENCH.md`'s instrument table

| `strip` | A precompressed strip clamped at angles (exact elastica), pushed at a point: every resting state, its stability (second variation of the energy), stiffness, the force-deflection path on both sides of every resting state (in SI with sizes), the barrier along that path and the saddle it crosses, symmetry; with real sizes, N/m, Hz, bending stress, and the assembled device in 3D | written for the Bench (design HV-1; W1 fixes) |

## Provenance

No new code or data from outside. SciPy's `CubicSpline` is now also used, for the energy check
(BSD-3-Clause, 1.16.1, already pinned).
