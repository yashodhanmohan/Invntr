# `buckled_beam`: the small-deflection model of a precompressed beam turned at one end

The model is Section 3 of Tissot-Daguette, Schneegans, Thalmann and Henein, "Analytical modeling and
experimental validation of rotationally actuated pinned–pinned and fixed–pinned buckled beam
bistable mechanisms", Mech. Mach. Theory 174 (2022) 104874 (CC BY 4.0). A beam of length $L$ and
stiffness $EI$, its ends brought $\Delta l$ closer, is turned at its right pivot. Its shape is the
linear (small-slope) solution of $EI\,y'' + P y = $ linear in $x$. The free parameter $kL$,
$k^2 = P/EI$, runs from the first buckling mode to the second, and every reading is a closed form in
$kL$, scaled by $\sqrt{\Delta l/L}$.

## What a second witness should check

The three known answers of 0.1.2 (the stable angle $2\sqrt{\Delta l/L}$ and the stored energy
$P_\mathrm{cr}\Delta l$ for both end conditions) are all at the stable state. They cannot see:

1. **The limits, which are the point of the instrument.** The moment limit, the angle limit (snap),
   the output's extreme, the switching energy and the $kL$ where they occur. None was checked
   against the source's published numbers.
2. **The fixed-pinned formulas away from rest.** They divided by $1 - \cos kL$, which is 0 at
   $kL = 2\pi$, inside the scanned range (4.493 to 7.725). The quotient is finite there; the formula
   was not.
3. **The range of validity.** The model is small-deflection. The source validated it against FEM
   up to $\Delta l/L = 0.0375$ (within 2.5 %); 0.1.2 accepted any $\Delta l < L$ without a word.
4. **Silent input handling.** A non-number in `precompressions_m` was dropped; two precompressions
   that round to the same result name overwrote each other; a jaw radius of 0 or less gave infinite
   or negative grip forces.
5. **The gripper readings** (jaw stroke, grip force) were never checked.
6. **Grid resolution.** The limits are the largest values on a grid of `points` values of $kL$; at
   the 200-point minimum the error is about $10^{-4}$, at the default 20000 about $10^{-8}$.

## Version 0.1.3 (11 December 2026): what changed

- The fixed-pinned readings are written with $q = a/(L(1 - \cos kL))$, so nothing divides by
  $1 - \cos kL$. The readings change in the last bits only.
- **Refused:** a precompression that is not a number, two that give the same result name, a jaw
  radius at or below 0.
- **New reading `warnings`:** a precompression above 0.0375 of the length is outside the source's
  validated range; the warning points to `elastica`, the exact model.
- The summary says the published limits are known answers and states the validated range.

## Known answers (11 cases)

1. Pinned-pinned stable slope $2\sqrt{\Delta l/L}$ (Euler's buckled sine). (0.1.2)
2. Pinned-pinned stored energy $\pi^2 EI\Delta l/L^2$. (0.1.2)
3. Fixed-pinned stored energy $20.1907\,EI\Delta l/L^2$. (0.1.2)
4. Pinned-pinned limits against the source's Eqs. 26–28 (3 figures, tolerance half a unit in the
   last figure): $M_\mathrm{in,lim} = 10.28$ at $kL = 1.58\pi$, $\theta_\mathrm{in,lim} = 2.07$ at
   $1.92\pi$, $\theta_\mathrm{out,max} = 2.56$.
5. Fixed-pinned limits against Eqs. 41–43: $M_\mathrm{in,lim} = 12.90$ at $kL = 6.49$,
   $\theta_\mathrm{in,lim} = 1.78$ at $kL = 7.59$, $M_\mathrm{out,max} = 15.31$.
6. Fixed-pinned stable state, exact. $\tan kL = kL$ gives $kL = 4.493409$. The length constraint
   $\Delta l = \tfrac12\int y'^2$ is done by quadrature, independently of the program's closed
   form. That gives $\theta_\mathrm{stable} = 2.494025\sqrt{\Delta l/L}$ and
   $M_\mathrm{stable} = 8.986819\,\tfrac{EI}{L}\sqrt{\Delta l/L}$ (the source: 2.49, 8.99).
7. Gripper, pinned-pinned: jaw stroke $r\theta_\mathrm{stable} = 3.162278$ mm at $r = 10$ mm.
8. Gripper, fixed-pinned: grip force $M_\mathrm{stable}/r = 4.856731$ N.
9. Pinned-pinned limits to 7 figures (10.277576, 2.0650564, 2.5562878): maxima of the closed forms
   found by `check/limits.py`, which derives the shapes and the length constraint itself (mpmath,
   25 digits).
10. Pinned-pinned switching energy at 5 mm. With $y = a\varphi(x/L)$,
    $U = \frac{EI}{L}\frac{\Delta l}{L}\int\varphi''^2/\int\varphi'^2$. The difference between
    the angle limit and the stable state is $29.681112\,\frac{EI}{L}\frac{\Delta l}{L}$
    = 25.362278 mJ (`check/limits.py`). $U$ is stationary at the angle limit ($dU = M\,d\theta$),
    so the grid adds only second-order error: tolerance $10^{-6}$.
11. Fixed-pinned switching energy at 5 mm: $39.508298\,\frac{EI}{L}\frac{\Delta l}{L}$
    = 33.759532 mJ.

The derivation behind 6 and 9. Pinned-pinned: $y = a(\sin kx - x\sin kL/L)$ and
$\Delta l = \tfrac12\int_0^L y'^2$. Fixed-pinned: $y = a(\sin k x - C(\cos kx - 1) - kx)$ with
$C = (kL - \sin kL)/(1 - \cos kL)$. $\theta_\mathrm{in} = y'(L)$, $M_\mathrm{in} = EI\,y''(L)$,
$M_\mathrm{out} = EI\,y''(0)$. Doing this by hand also confirmed the program's closed forms term by
term.

## Cross-check with `elastica` (reported, not a known answer)

At $\Delta l = 5$ mm ($\Delta l/L = 0.025$), the exact elastica (0.2.0, 800 nodes) gives normalised
pinned-pinned limits of 10.332, 2.0715 and 2.5708. That is 0.5 %, 0.3 % and 0.6 % above this model:
the small-deflection error, of order $\Delta l/L$. As $\Delta l \to 0$ the elastica's limits converge
to this model's to 5 figures (elastica's own known answers 4 and 5).

## What it does not do

- Large deflection (use `elastica`), axial stretching, tension (past the zero-compression point),
  dynamics of the snap, friction in the pivots.
