# strip: notes

The program is `packs/core/src/bin/bench-strip.rs` (Rust). The manifest runs the compiled binary
`bin/bench-strip`. That binary is the only file in `hash_files`.

## What it does

A thin strip is clamped at both ends at given angles. Its ends are pushed together by
$\delta = \Delta l/L$ (the precompression), so it buckles. The strip is then pushed sideways at
one point (`load_at`) with the deflection $d$ prescribed. The model is the planar elastica: bending
only, no stretch.

For each precompression it gives:

- the resting states it finds (zero push force): deflection, energy, axial force, push stiffness,
  stability;
- the force-deflection path on both sides of the stable states, and where and why each end stops;
- the barrier along that path and the saddle it crosses;
- with sizes ($EI$ and length, or $E$, thickness, width and length): the same in m, N, J, N/m and
  mJ, bending stress, and with `mass_kg` a natural frequency.

Files written: `curves.csv` and `scene.glb`.

The dimensionless readings ($d/L$, $F L^2/EI$, $U L/EI$, $k L^3/EI$) are always written. The SI
readings are added when sizes are given.

## Method

**Unknowns.** With $L = 1$ and $EI = 1$: the tangent angle $\theta$ at $N+1$ nodes, an axial
multiplier $p$, a transverse multiplier $v$, and the push force $f$. `nodes` sets $N$ (default
400; an odd number is lowered by one).

**Equations.**

- $\theta'' - p\sin\theta + (v - f\,\sigma)\cos\theta = 0$ at inner nodes, by central differences.
  $\sigma$ is 0 before the pushed node, $\tfrac12$ at it, 1 after it.
- $\theta(0) = \theta_L$, $\theta(1) = \theta_R$.
- $\int \cos\theta\,ds = 1 - \delta$ and $\int \sin\theta\,ds = 0$ (trapezoid rule).
- $d = \int_0^{s_c} \sin\theta\,ds$ up to the pushed node.
- Energy $U = \tfrac12 \sum \left((\theta_{i+1} - \theta_i)/h\right)^2 h$.

The reported `axial_force` is $P = -p$: compression is positive.

**End angles.** `bidirectional`: left $\alpha + \beta$, right $\alpha - \beta$. `unidirectional`:
left $\alpha + \beta$, right $-(\alpha - \beta)$. `angles`: as given. `imperfection_deg` (default
0.01°) is added to both end angles in the solve. The reported `theta_left_deg` and
`theta_right_deg` do not include it.

**Solver.** Newton's method. Each step solves a tridiagonal system with a few extra rows and
columns, by elimination with row pivoting and a small dense solve. It stops when the largest
change is below $10^{-11}$ of the largest unknown, within 60 steps. For the push stiffness solve
only, a 60th step below $10^{-9}$ of the largest unknown is also accepted.

**Resting states.** Newton is started from three guesses with $f = 0$ and $d$ free: the first
buckling shape with each sign, and one antisymmetric (S-shaped) guess. Duplicates are dropped.
There is no other search, so a state that none of the three guesses leads to is not found.

**Push stiffness.** A central difference of the force at $d \pm 10^{-7}$.

**Stability.** The second variation of the energy, with the ends clamped, the end shortening held
and no load (derived below). The matrix is minus the inner block of the Jacobian. The two
constraint directions are removed with two Householder reflections. The eigenvalues of what is
left come from a Householder reduction to tridiagonal form and the implicit QL method.

- `stability_eigenvalue` is the smallest. `lowest_eigenvalues` gives three. `unstable_directions`
  counts those below $-10^{-8}\max(1, |p|)$. `stable` means the smallest is above zero.
- `stable_by_old_test` is an older test: found from a first-mode guess and positive push
  stiffness. `stability_tests_disagree_on_states` appears only when the two tests differ.

**Path.** Pseudo-arclength continuation from the lowest stable state, in both directions. It aims
for a margin below the lowest stable state and a margin above the highest stable state.

- `margin` is a fraction of that state's deflection (default 0.5). `margin_d_over_L` gives it as
  an absolute $d/L$.
- The step starts at 0.005 and is at most 0.01. It is halved when the corrector fails.
- If $d$ moves backwards, the step is retried at a quarter of its length until it is below
  $10^{-5}$. Then the branch ends there as a fold. So the curve stays single-valued in $d$.
- `cases.*.curve` gives the reason each end stopped: the margin, the force cap, an axial cap
  (nearly taut, or compression), a fold, a deflection limit, a failed continuation, or the step
  limit of 4000.
- The force cap is `force_cap`, or 5 times the state's push stiffness times the margin. The axial
  cap is $|p| > 4\,(8.99\pi)^2$. The deflection limit is 1.6 times
  $(2/\pi)\sqrt{\delta} + |\theta_L| + |\theta_R|$, with the end angles in radians and the
  imperfection included.

**The outward side is short.** An inextensible strip pushed at its middle cannot pass
$d = \tfrac12\sqrt{1 - (1-\delta)^2}\,L$, where it is pulled straight. For a flat clamped strip at
small $\delta$ that is $\pi/(2\sqrt2) \approx 1.11$ times the rest deflection. So with the default
margin of 0.5 the outward end of such a strip cannot reach the margin.

**Curve checks.**

- `energy_vs_force_integral`: the largest gap between $U(d) - U(d_0)$ and $\int F\,\mathrm{d}d$,
  over the energy range. The end shortening is held, so the axial force does no work. The integral
  is of a not-a-knot cubic spline through the force column.
- `oddness_mismatch`: the largest $|F(d) + F(-d)|$ over the largest $|F|$, at 201 points, with
  linear interpolation. It means something only for a strip that is symmetric about its middle
  point and pushed at the middle.

**Barrier.** These readings exist only when there are at least two stable states.

- The snap forces are the largest and smallest force on the path between the lowest and highest
  stable states.
- The path's energy peaks where its force crosses zero, because $\mathrm{d}U/\mathrm{d}d = F$.
  That point is a resting state. It is refined by Newton with the force held at zero and reported
  as `path_saddle`.
- The refined point is kept only if it lies strictly between the two states and has at least one
  unstable direction. Then `path_barrier_from_lower` and `path_barrier_from_upper` are its energy
  above each state.
- If it is not kept, `path_saddle` is null and the path barrier is the curve's own energy peak,
  unrefined. `path_barrier_note` says so when the refined point was rejected.
- If the curve's range of $d$ does not span from the lowest to the highest stable state, there are
  no path barrier readings, the snap forces are null, and `path_barrier_note` says why.
- `curve_energy_peak_above_lower` is the barrier read from the curve's own energy column.
- `energy_barrier_from_lower`, `energy_barrier_from_upper` and `energy_barrier_mJ` are copies of
  the path barrier (since 0.3.0).
- `other_state_energy_above_lower` is the highest energy among the unstable states that are not
  the path saddle. `pushed_path_passes_s_state` says whether the path saddle is the state found
  from the antisymmetric guess.

**SI.** With $EI$ and length: deflection times $L$, force times $EI/L^2$, energy times $EI/L$,
stiffness times $EI/L^3$. $EI$ is given, or $E w t^3/12$. With `mass_kg`, a state with positive push stiffness
gets $f = \sqrt{k/m}/2\pi$. With $E$ and thickness, the bending stress is $E\,t/2$ times the peak
curvature, at rest and per mm of deflection.

**Files.**

- `curves.csv`: one branch per case, sorted by $d$. Columns `precompression_pct`, `d_over_L`,
  `force`, `energy`, `case`, `deflection_m`, `force_N`, `energy_J`. The last three are empty
  without sizes. `dynamics` has the inputs `curve`, `curve_x`, `curve_force`, `curve_EI_Nm2` and
  `curve_length_m` to read it.
- `scene.glb`: stable states of the last precompression. With length, thickness and width it
  draws the highest one, and the lowest as a ghost, inside an assembly (see the limits).

Some `curve` fields are repeated at case level (`curve_from_d_over_L`, `curve_end_below` and so
on). `all_states` lists every state and path saddle of every case.

## Derivations behind the known answers

Notation: $L = 1$, $\theta(s)$ is the tangent angle, $U = \tfrac12\int\theta'^2\,ds$, and $P$ is
the axial compression.

**Second variation.** The constraints are $\theta(0) = \theta_L$, $\theta(1) = \theta_R$,
$\int\cos\theta = 1 - \delta$ and $\int\sin\theta = 0$. The Lagrangian is
$\tfrac12\int\theta'^2 + \mu_1\left(\int\cos\theta - 1 + \delta\right) + \mu_2\int\sin\theta$.
Matching its Euler-Lagrange equation with the program's equation
$\theta'' - p\sin\theta + v\cos\theta = 0$ gives $\mu_1 = -p$ and $\mu_2 = -v$. Then

$$\delta^2 L[\eta] = \int\eta'^2 + \int (p\cos\theta + v\sin\theta)\,\eta^2$$

on $\eta(0) = \eta(1) = 0$ with $\int\sin\theta\,\eta = \int\cos\theta\,\eta = 0$.

In the program, the equation at each node is $-1/h$ times the gradient of the discrete energy. So
the Hessian is $-h$ times the Jacobian's inner block. The reported eigenvalues are those of minus
that block on the allowed $\eta$, which approximate $\delta^2 L / \int\eta^2$.

**Flat strip, Euler state (small $\delta$).** Here $\theta \approx \epsilon\sin 2\pi s$ and
$P = 4\pi^2$. The allowed $\eta$ satisfy $\int\eta = 0$ and $\int\eta\sin 2\pi s = 0$. The
eigenproblem is $-\eta'' - 4\pi^2\eta = \mu\eta + c_1 + c_2\sin 2\pi s$.

- The modes $\sin 2n\pi s$, $n \ge 2$, give $\mu = 4n^2\pi^2 - 4\pi^2 \ge 12\pi^2$.
- The modes that are even about the middle need $\int\eta = 0$. That gives
  $\eta = \cos k(s - \tfrac12) - \cos(k/2)$ with $\tan(k/2) = k/2$, so $k = 8.98682$ and
  $\mu = k^2 - 4\pi^2 = 80.7629 - 39.4784 = 41.2845$.
- The smallest is 41.2845, so the state is stable.

**Flat strip, S state.** $P = k^2 = 80.7629$. Now $\sin 2\pi s$ is allowed and gives
$\mu = 4\pi^2 - k^2 = -41.2845$. It is the only negative eigenvalue. The next two are
$16\pi^2 - k^2$ and $15.4505^2 - k^2$, both positive. So there is one unstable direction.

**Barrier in the small-deflection limit.** Linearised, $\theta'' + P\theta = v$ with
$\int\theta = 0$. So $\int\theta'^2 = P\int\theta^2 = 2P\delta$, and $U = P\,\delta$ for any
buckled mode. The pushed path crosses the S mode, so the barrier is
$(k^2 - 4\pi^2)\,\delta = 41.2845\,\delta$ to leading order in $\delta$.

**The two S states.** In a flat strip the S-shaped state and its mirror image have the same
energy. The pushed path crosses one of them. Tilting both clamps the same way makes the two
different, so the state found from the antisymmetric guess need not be the one the path crosses.

## Known answers (4 cases, 35 checks in the manifest)

1. **Nearly straight strip, $\delta = 10^{-4}$, imperfection 0.** Rest deflection
   $(2/\pi)\sqrt{\delta}$ (0.2 %). Axial load $4\pi^2$ at the Euler state and 80.763 at the S
   state (0.1 %). Stability eigenvalues $+41.2845$ at both Euler states and $-41.2845$ at the S
   state, with one unstable direction (0.2 %).
2. **Exact elastica, $k = \sin 15^\circ$.** $\delta = 2 - 2E(k)/K(k)$, rise $k/K(k)$,
   $P = (4K(k))^2$ (0.1 %). The curve is odd ($10^{-3}$). Its energy is the integral of its force
   ($5 \times 10^{-5}$ of the energy range). The curve's range reaches the upper state. Both Euler
   states are stable.
3. **Nearly straight strip with sizes.** Peak curvature $4\pi\sqrt{\delta}/L$, bending stress
   $E\,t/2$ times that (0.3 %). $EI = E w t^3/12$ and the length come back as readings
   ($10^{-12}$).
4. **Nearly flat strip, $\delta = 10^{-4}$, imperfection $10^{-3}$°, margin 0.05.** Path barrier
   from each state and the curve's energy peak: $41.2845 \times 10^{-4}$ (0.5 %). Path saddle:
   axial load 80.763, eigenvalue $-41.2845$ (0.5 %), one unstable direction. The curve is odd, and
   its energy is the integral of its force. The curve's range reaches the upper state and both ends
   stop at the margin, $3.1831 \times 10^{-4}$ past each state (5 %).

## Sources

The known answers are classical results for a clamped strip: the Euler load $4\pi^2$, the
elastica in elliptic integrals, and the derivations above. The manifest names no book or paper
for them. No number comes from a measurement.

The numerical routines (bordered tridiagonal solve, continuation, Householder reduction, QL
eigenvalues, cubic spline) are written in the source file. The file records no outside origin for
them.

## Third-party code

- `serde_json` (MIT OR Apache-2.0): reads the request, writes the result.
- `bench-protocol` and `bench-scene`: crates of this repository. `bench-protocol` depends on
  `libm` (MIT) through `bench-portable-math`. `bench-scene` depends on `gltf`
  (MIT OR Apache-2.0).
- The pack also lists `image` and `serde`. This program does not call them directly.

## What the model does not cover

- **Stretch.** The strip is inextensible. Near the taut limit a real strip stretches.
- **Other branches.** The curve follows one branch from the lowest stable state. A stable state
  on another branch is listed in `states` but is not on the curve. The program does not test
  this: `curve.stable_states_on_path` and `curve.reaches_upper_state` only compare a state's
  deflection with the curve's range of $d$. A fold ends the curve. What lies past it is not
  written.
- **States the three guesses miss.** See "Resting states" above.
- **Stability under load.** The stability check is for the free strip at rest. It does not say
  which points along the curve are stable when the force is prescribed.
- **Exact symmetry.** With imperfection 0 the pushed path can stay mirror-symmetric. No case
  relies on that path. Cases 1 and 3 use imperfection 0 but check states only.
- **The caps are stopping rules, not physics.** Raise `force_cap` or `margin_d_over_L` for more
  outward data.
- **`oddness_mismatch` for a strip that is not symmetric** (unidirectional, or $\beta \ne 0$)
  means nothing.
- **Curvature along the strip.** Only the peak curvature and its peak change per unit deflection
  are reported, not a profile.
- **Patches, mass and frame.** There is no laminated patch and no strip mass in the model.
  `mass_kg` is a point mass used only for the natural frequency. With length, thickness and width
  given, `scene.glb` draws an assembly: the strip (thickened so it can be seen), two piezo
  patches, two clamps, a frame, a trim wedge with a screw, and with `mass_kg` a mass sized for a
  density of 17000 kg/m³. These parts are drawings only. None of them enters the calculation.
- **Motion.** The path is quasi-static.

## History

- The first version of this instrument was a Python script, `run.py`, on NumPy and SciPy. That
  file is deleted. Numbers once written in this file (measured errors, a named design's results,
  run ids) came from that version and have been removed. They have not been run again with this
  program.
- Before 0.3.0, `energy_barrier_*` gave the energy of the S-shaped state found from the
  antisymmetric guess. Since 0.3.0 it gives the barrier along the pushed path. The S-shaped
  state's energy is `other_state_energy_above_lower`.
- With the Python version, the route the continuation took at imperfection 0, or below about
  $3 \times 10^{-4}$° at $\delta = 10^{-4}$, was seen to depend on step size. This has not been
  checked again with this program.
