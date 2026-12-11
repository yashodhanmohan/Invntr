# `channel2d`: 2D lattice Boltzmann flow (D2Q9, BGK)

Two modes on a D2Q9 lattice with the BGK collision:

- **poiseuille:** fluid between two walls (half-way bounce-back), driven by a uniform body force
  $g$ chosen so the exact parabola peaks at `u_lattice`. It starts from rest and is compared with
  the exact profile $u(y) = \frac{g}{2\nu}y(H - y)$, $H$ = ny − 2, $\nu = (\tau - \tfrac12)/3$.
- **cylinder:** uniform inflow (Zou–He) past a cylinder at Reynolds number `Re`, outflow by copying,
  and **periodic top and bottom**. That is a row of cylinders `ny` cells apart, not a walled channel.
  The Strouhal number comes from the zero crossings of the cross-stream velocity at a probe
  $3D$ behind the cylinder.

The kernel fills every input from the manifest's defaults, so the defaults in the manifest are what
runs.

## What a second witness should check

The two known answers of 0.1.2 (Poiseuille within 1 % at $\tau = 0.8$, the Re 100 Strouhal number
in a 0.16–0.22 band) cannot see any of these:

1. **An unfinished start-up.** Poiseuille starts from rest, and the slowest mode decays as
   $e^{-\nu\pi^2 t/H^2}$. At the manifest defaults (ny 100, 20000 steps, $\tau$ 0.8) the centre is
   still 13.2 % short. 0.1.2 reported `rel_error` 0.132 with status ok, as if the method were
   13 % wrong.
2. **Where the wall is.** Half-way bounce-back puts the wall half a cell outside the last fluid
   node only for one $\tau$. Elsewhere the BGK solution is the exact parabola plus a uniform slip.
   A 1 % band cannot tell a correct wall from a misplaced one.
3. **Defaults that were not the program's.** The program's own fallbacks (nx 240, ny 80, D 16,
   u 0.06 for the cylinder, ny 20 and 4000 steps for Poiseuille) never ran, because the kernel
   always passes the manifest's (400, 100, 20, 0.08, 20000). A reader of the code was misled.
4. **A wake that should not shed.** Below Re ≈ 47 the wake of a lone cylinder is steady; no case
   checked that the instrument reports no Strouhal number there.
5. **The output list** had one key named `"u_max, u_max_exact, rel_error"`, and several readings
   (`shedding_periods`, `probe_amplitude_over_U`, `tau`, `nu_lattice`, `mass_ratio`) were not
   declared.
6. **What the cylinder number means.** With periodic sides and $D/\text{ny} = 0.2$ the Strouhal
   number is that of a cylinder row, raised by the blockage; it is not the lone cylinder's 0.164.
   No published value for this exact set-up was found, so that case stays a band.

## Version 0.2.0 (11 December 2026): what changed

- **New readings `startup_left`, `converged`, `warnings`** (Poiseuille). `startup_left` is the
  share of the final centre speed still missing after the run, from the exact start-up series
  $\sum_{n\ \mathrm{odd}} \frac{32}{\pi^3 n^3}(-1)^{(n-1)/2} e^{-\nu n^2\pi^2 t/H^2}$. `converged` is
  `startup_left` $< 10^{-4}$; otherwise a warning says how many steps would reach 0.01 %.
- The program's fallback defaults now equal the manifest's (no change to any run through the
  kernel).
- The output list is corrected; the summary says the sides are periodic and which inputs each
  mode uses.
- Unchanged: the solver and every existing reading.

## Known answers (6 cases)

1. Poiseuille, $\tau = 0.8$, 32 cells: peak within 1 % of $gH^2/8\nu$. (0.1.2)
2. Cylinder, Re 100: Strouhal in 0.16–0.22, at least 3 periods, probe amplitude above 0.1 U.
   (0.1.2; a sanity band, not a closed form.)
3. Poiseuille at $\tau = \tfrac12 + \sqrt3/4$: with $\Lambda = (\tau - \tfrac12)^2 = 3/16$ the
   half-way bounce-back wall sits exactly half a cell out, so the parabola is exact. Here the error
   is $< 10^{-9}$ after 20000 steps (start-up left $8\times10^{-13}$).
4. Poiseuille at $\tau = 1.2$, 32 cells: the slip is $(g/\nu)(16\Lambda - 3)/24$, uniform across
   the channel. So $u_\max = 0.049951171875 + 7.877604\times10^{-5} = 0.0500299479$, to $10^{-8}$.
5. Poiseuille at the defaults: not steady. The exact start-up series at the centre nodes gives
   $u_\max = 0.0694161$ (13.2 % short), and `startup_left` 0.1321537, both to $10^{-3}$ (the series
   is continuous in time; the lattice is second order). `converged` is false.
6. Cylinder at Re 20: no shedding, `strouhal` null. The onset is near Re 47 for a lone cylinder;
   confinement raises it.

On sources for 3 and 4:

- The result for 3 ($\Lambda = 3/16$) is the two-relaxation-time theory of Ginzburg and
  d'Humières. The slip of 4 is written as I recall it from that theory.
- Neither paper was re-opened for this version. Both were confirmed exactly, before the
  instrument ran, by `check/lbm_check.py`. That is a separate numpy D2Q9 written for this check
  with the same forcing (post-collision $3w_i c_{ix}g\rho$, velocity reported as
  $\sum c f/\rho + g/2$).
- It gives slips of $-1.015625\times10^{-4}$ at $\tau = 0.8$ and $+3.15104\times10^{-4}$ at
  $\tau = 1.2$ (both exactly $(g/\nu)(16\Lambda - 3)/24$), and $4\times10^{-14}$ at
  $\tau = \tfrac12 + \sqrt3/4$.

## Sources

- I. Ginzburg and D. d'Humières, "Multireflection boundary conditions for lattice Boltzmann
  models", Phys. Rev. E 68 (2003) 066614. Recalled, not re-opened.
- T. Krüger et al., *The Lattice Boltzmann Method: Principles and Practice*, Springer (2017),
  Ch. 5 (bounce-back and its wall location). Recalled, not re-opened.
- C. H. K. Williamson, "Vortex dynamics in the cylinder wake", Annu. Rev. Fluid Mech. 28 (1996)
  477–539; M. Provansal, C. Mathis and L. Boyer, J. Fluid Mech. 182 (1987) 1–22: the steady wake
  below Re ≈ 47 and St ≈ 0.164 at Re 100. Recalled, not re-opened.
- The start-up series of plane Poiseuille flow (separation of variables of
  $u_t = \nu u_{yy} + g$ from rest) is derived in the code comment and here.

## What it does not do

- Walls at the top and bottom of the cylinder mode, curved-wall boundary conditions (the cylinder
  is a staircase of cells), drag and lift coefficients, 3D flow, turbulence models.
- Mass is not exactly conserved in cylinder mode (inflow and outflow conditions); `mass_ratio`
  reports the drift.
