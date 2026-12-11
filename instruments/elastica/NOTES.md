# `elastica`: the exact planar elastica of a precompressed beam turned at one end

An inextensible beam of length $L$, ends $L - \Delta l$ apart, right end pinned and turned (angle
control), left end pinned or clamped. The unknown is the angle $\theta(s)$ of the centre line. The
equation is $\theta'' - p\sin\theta + v\cos\theta = 0$ (with $p$, $v$ the end forces times
$L^2/EI$), with the end distance and zero transverse offset as constraints. It is solved by finite
differences on `nodes` points and Newton. A pseudo-arclength continuation then follows the
equilibrium path from the stable state, through the moment limit, to the fold where the beam snaps
(the angle limit). This is the exact counterpart of `buckled_beam`.

## What a second witness should check

The three known answers of 0.1.2 (the stable state at 30° and 60° end slope from elliptic
integrals, and the fixed-pinned Euler load) are all at rest. The continuation, which gives every
limit, was never checked. A second witness should check:

1. **Whether the path reaches the fold.** 0.1.2 stopped after 5000 steps whatever happened. Its
   step was scaled by $\sqrt{\Delta l/L}$, but $p$ moves by $O(1)$ along the path (from $\pi^2$ to
   about $(2\pi)^2$). So below $\Delta l/L \approx 10^{-4}$ the path ran out of steps before the
   fold, and the last point was reported as the "angle limit" with status ok. At
   $\Delta l = 0.01$ mm on a 0.2 m beam the angle limit came out 0.031 (normalised), against the
   true 2.065.
2. **The corrector's stopping test.** Newton stopped only when the update fell below $10^{-12}$ of
   the largest unknown. Below $\Delta l/L \approx 10^{-4}$ rounding sits just above that, every
   step was rejected, and the path again ended short.
3. **The fold and the readings there.** 0.1.2 fitted a parabola through three path points as if
   they were equally spaced; the step adapts, so they are not. The reading at the fold (for
   example the fixed-pinned output moment) moved by about $3\times10^{-4}$ with the step size.
4. **Limits against an independent value.** As $\Delta l \to 0$ the elastica's normalised limits
   must tend to the small-deflection ones, published by the source of `buckled_beam`.
5. **Energy and force at rest, and the switching energy.** No case checked `energy_stable_mJ`,
   `axial_force_stable_N` or `energy_to_switch_mJ`.
6. **Inputs.** 0.1.2 checked nothing: no precompression, a negative one, one longer than the beam,
   or a non-number (dropped silently).
7. **Result names.** The summary said the readings are "named as buckled_beam names them". The
   reading names are; the per-precompression key is not quite. Here it rounds the millimetres to
   5 significant figures, there to 6 decimals.

## Version 0.2.0 (11 December 2026): what changed

- **Path scaling:** $p$ is weighted by $(\Delta l/L)/p_0^2$ in the arclength norm, so every part of
  the path is $O(\sqrt{\Delta l/L})$. The path has about 400 points whatever $\Delta l$ is (steps
  between $0.005$ and $0.015\sqrt{\Delta l/L}$), with a cap of 20000.
- **Corrector:** also stops when the update is below $10^{-9}$ of the largest unknown and no longer
  shrinking (rounding reached). A rejected step no longer records the same point twice.
- **Fold:** found where $d\theta_\mathrm{in}/ds$ (the tangent's last part) changes sign, at the
  arclength given by linear interpolation of that derivative. Every reading at the fold is the
  quadratic through the three nearest path points, on their true arclengths, at that point. An
  interior extreme (the moment limit, the largest output angle) is the vertex of the quadratic on
  true arclengths. A path that ends before the fold is **refused**.
- **Refused:** precompressions that are not numbers, not between $10^{-6}L$ and $L$, or repeated;
  non-positive dimensions or $E$; `nodes` outside 50 to 20000.
- **Accuracy now:** against a run with steps ten times smaller, every limit agrees to
  $3\times10^{-7}$ (at $\Delta l$ = 5 and 30 mm, both end conditions, $L$ = 0.2 m). Before, at 5 mm, the
  fixed-pinned output moment at the fold differed by $3\times10^{-4}$ between step sizes.
- `path_points` and `curves.csv` change (about 400 rows a precompression). The readings at rest
  are unchanged.
- Tested from $\Delta l/L = 10^{-6}$ to 0.5 for both end conditions. Pinned-pinned at
  $\Delta l/L = 0.75$ is refused (the path does not reach the fold).

## Known answers (6 cases)

1. Pinned-pinned, end slope 30°: $\Delta l/L = 2 - 2E(k)/K(k)$ and $pL^2/EI = (2K(k))^2$,
   $k = \sin 15°$. (0.1.2)
2. The same at 60°. (0.1.2)
3. Fixed-pinned, nearly straight: axial force $20.1907\,EI/L^2$ ($\tan kL = kL$). (0.1.2)
4. Pinned-pinned at $\Delta l/L = 5\times10^{-6}$. The angle limit, moment limit and largest
   output angle match the small-deflection limits $2.0650564$, $10.277576$, $2.5562878$ times
   $\sqrt{\Delta l/L}$ (and $EI/L$ for the moment), to $2\times10^{-4}$. Those limits are
   published to 3 figures as 2.07, 10.28, 2.56 (Tissot-Daguette et al. 2022, Eqs. 26–28) and
   computed to 7 figures by `instruments/buckled_beam/check/limits.py`.
   - The tolerance covers the large-deflection correction ($O(\Delta l/L) = 5\times10^{-6}$) and
     the finite differences ($O(1/\text{nodes}^2)$; measured $1.3\times10^{-5}$ at 800 nodes).
   - The switching energy matches $29.681112\,\frac{EI}{L}\frac{\Delta l}{L}$ to the same
     tolerance.
   - Fails on 0.1.2, whose path stops at 5000 points short of the fold.
5. Fixed-pinned at $\Delta l/L = 5\times10^{-6}$: angle limit, moment limit, output moment at the
   fold and output moment at rest match 1.7817760, 12.895447, 15.313534 and 8.9868189 (source
   Eqs. 40–43: 1.78, 12.90, 15.31, 8.99), to $2\times10^{-4}$. Switching energy
   $39.508298\,\frac{EI}{L}\frac{\Delta l}{L}$. Fails on 0.1.2.
6. Pinned-pinned at 30° end slope, energy and force at rest. Along the elastica
   $\theta'^2 = 2p(\cos\theta - \cos\alpha)$. So $\int_0^1\theta'^2 = 2p(\lambda - \cos\alpha)$
   with $\lambda = \int\cos\theta = 1 - \Delta l/L$. That gives
   $U = \tfrac{EI}{L}p(1 - \Delta l/L - \cos\alpha) = 23.18841$ mJ and $P = pEI/L^2 = 1.745938$ N,
   with $p = (2K(k))^2$ (mpmath).

## What it does not do

- Extension or shear of the beam, contact with the walls, tension beyond the zero-compression
  point (the path stops there), moment control past the moment limit (the snap itself), dynamics.
- No known answer covers large deflection away from rest: the limits at, say, $\Delta l/L = 0.1$
  have no published value or closed form here. Their accuracy rests on the step-size and node
  convergence above, not on an independent witness.
