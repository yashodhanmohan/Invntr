# dynamics: notes

## What it is

`instruments/dynamics/` holds `instrument.json` and this file. The program is Rust
(`packs/core/src/bin/bench-dynamics.rs`), built into `bin/bench-dynamics`; it calls no outside
program. Until version 0.1.1 it was Python (NumPy, SciPy, matplotlib); the Rust version was written
after it and is admitted on the same known answers.

## Provenance rows for `PROVENANCE.md`

| What | Project | Licence | Version | Use |
|---|---|---|---|---|
| ODE integrator (Dormand-Prince 5(4), Shampine's dense output, event location) | written in Rust for this instrument, after SciPy's `RK45` | SciPy is BSD-3-Clause | SciPy 1.16.1 was the reference | the method re-implemented; until version 0.1.1 the program was Python and wrapped `scipy.integrate.solve_ivp` (DOP853) |
| Cubic spline, root search (Brent), bounded scalar search (Brent) | written in Rust, after SciPy's `CubicSpline`, `brentq`, `minimize_scalar` | SciPy is BSD-3-Clause | 1.16.1 was the reference | re-implemented |
| Plot | drawn by the pack's own line plotter (`bench_core_instruments::write_line_plot`) | this project's | | written here; the Python version wrapped matplotlib |
| Arrays | NumPy | BSD-3-Clause | 2.3.2 | wrapped |

Formulas used. Each is written out in `run.py` and was checked numerically in admission:
- The lumped piezo pair `m u'' + c u' + K u + theta V = -m a`, `C_p V' + V/R = theta u'`. This is
  the linear two-port of E. Halvorsen, "Optimal load and stiffness for displacement-constrained
  vibration energy harvesters", arXiv:1603.01909 (2016), eqs. 1–5, which I opened and read. Its
  resistive-load power (eq. 9), `P = ½ ΔK ω²τ/(1+(ωτ)²) |X0|²` with ΔK = θ²/C_p and τ = R C_p, is
  identical to |V|²/(2R) in `run.py`. Halvorsen's paper optimises stiffness and load together.
  The fixed-frequency optimum `R_opt^2 = (a^2+b^2)/((b w C_p)^2 + (a w C_p + w theta^2)^2)` was
  derived in `run.py` from dP/dR = 0 and checked against an independent script. It tends to
  1/(ωC_p) at weak coupling, which is eq. 9's optimum at fixed X0. Admission checks it against the
  time-domain load search. Erturk and Inman's book (Wiley 2011) is the usual reference for the
  same model; I did not open it.
- Coupling convention: `coupling_k2` = θ²/(K_short C_p), the generalised (expedient) coupling.
  Halvorsen's k² = θ²/(K_open C_p) equals coupling_k2/(1+coupling_k2). The two differ by under 4 %
  at the values used here.
- The ideal matched transducer `P = m A^2 / (16 zeta w_n)` (Williams and Yates 1996, as used by
  `resonator`).
- The closed forms for the stop's restitution and contact time come from the exact solution of a
  damped oscillator. They were derived for this instrument.

Patch materials. Both sources are open access and CC BY. Only numbers were taken; no text or data
files were kept.
- PVDF: d31 23 pC/N, E 2–4 GPa, film 52 µm, from *Micromachines* 15 (2024) 274, Table 2
  (https://pmc.ncbi.nlm.nih.gov/articles/PMC10891705/table/micromachines-15-00274-t002). Relative
  permittivity 6–12 (12 was used), from the review in *J. Mater. Chem. A* (2017), doi
  10.1039/c6ta09590a.
- PZT-5A: s11E 16.4e-12 m²/N, d31 −171 pC/N, ε33T 1.53e-8 F/m, from *Sensors* 11 (2011) 7285,
  Table 5 (https://pmc.ncbi.nlm.nih.gov/articles/PMC3231675/table/t5-sensors-11-07285).

## Line for `BENCH.md`'s instrument table

| `dynamics` | One mass on any spring (stiffness, a strip's force-deflection curve, inline points), shaken at its base over time: end stops, snaps between wells, an ideal or piezoelectric transducer on a load (power against load, best load), sweeps up and down, shocks (SciPy DOP853 with events) | written for the Bench (roadmap P3, design HV-1) |

## Model limits (what it does not do)

- **It has one degree of freedom.** The strip is reduced to the force needed to hold its middle
  at a given deflection (the quasi-static path under displacement control). The strip's own mass,
  its higher modes, the rotation of the tungsten mass, and any change of the strip's shape away
  from that path during fast motion are all ignored. Near a snap, the real strip can take another
  path.
- **The spring is extrapolated beyond the curve's data.** It uses the end value and slope plus a
  fitted curvature ("quadratic"), or the end tangent ("linear"). r0550's curve starts exactly at
  the lower resting state, so the outward half of every swing is extrapolated. The instrument
  reports the time spent outside the data and the largest excursion beyond it, and warns. Every
  HV-1 answer was run under both rules.
- **Damping is viscous and constant (ζ about the small-signal frequency).** Amplitude-dependent
  damping (clamp friction, air) is not modelled.
- **The stops are a push-only Kelvin-Voigt pad, linear in squeeze.** Polymer pads stiffen as they
  are squeezed and are rate-dependent. The pad's own mass is ignored, and the pad recovers
  instantly. Integration uses `max_step` = period/200, so a grazing touch shallower than about
  0.5 µm can be missed.
- **The piezo is the lumped pair only.** The patch-to-(θ, C_p) conversion was done by hand
  (`hv1/patch_constants.py`). The method assumes a thin patch, takes the curvature at the patch
  from r0550's peak curvature with an assumed linear fall to zero at L/4, and adds the patch's own
  bending stiffness as `extra_stiffness_N_per_m`. The load is resistive only: there is no
  rectifier, storage or dielectric loss. The patch's effect on the buckled shape is not modelled.
- **The trim is modelled as `tune_to_Hz`.** This scales the whole curve's force so that the
  small-signal frequency is the one asked for. A real squeeze trim also changes the curve's
  shape.
- **Steady state is declared when two 10-cycle blocks agree to `settle_tol`.** Chaotic or snapping
  motion never settles: it is reported as unsettled, with averages over the measurement window.
- **Shock was admitted on one closed form only** (a short half-sine on a linear spring). Gravity,
  and the cubic spring term are implemented but not admitted on any case. There is one integrator,
  Dormand-Prince 5(4); `method` takes only `RK45` (versions up to 0.1.1 also took the names
  DOP853, Radau and LSODA and ran RK45 for all of them).
- **The energy balance error mixes two causes.** It reflects the integrator's error and the
  consistency of the curve's energy. With the default rtol of 1e-9 it is about 1e-7 to 1e-6 on
  the HV-1 curve. Admission shows it converges as rtol is tightened.

## What `strip` should output to make this chain cleaner (I may not edit it)

1. **The force-deflection path beyond both resting states**, out to at least ±(swing + margin):
   in practice ±1.5 mm beyond rest for HV-1. r0550 stops exactly at the lower state (0 mm of data
   outward) and 0.017 mm past the upper one. The extension is the largest single uncertainty in
   the dynamics answers.
2. **The curve in SI beside the dimensionless one** (`deflection_m`, `force_N`, `energy_J`), and
   `length_m` as a reading. Today the chain needs `EI_Nm2` from the readings and L from the
   inputs, and an `@run:` reference cannot reach inputs.
3. **The barrier along the path, not only to the symmetric saddle.** r0550's `energy_barrier_mJ`
   (1.307 mJ) belongs to a different stationary state from the one the point-pushed path crosses.
   It is the zero-deflection state of r0550's `states` list; I have not checked its shape. The path
   the mass actually follows crosses at only 0.168 mJ (from the curve's own energy column, and
   reproduced by `dynamics`): 7.8 times lower. Anything that reads `energy_barrier_mJ` as "the
   knock needed to snap" is 7.8 times optimistic.
4. **The curvature along the strip per unit deflection at rest** (a profile, not only its peak),
   so that a patch's force factor can be computed rather than assumed. Better still, a
   laminated-patch option (patch thickness and modulus), so the patch's stiffening and coupling
   come from the elastica rather than by hand.
5. **One file per case**, or a `case` column that can be filtered by name. `curve_filter` works,
   but precompression in percent is a float key.

## Findings the master should know before R0

- At 2.8 mm/s the linear estimate (r0551: 254 µW, ±0.64 mm) does **not** hold on the real curve.
  The strip's well is strongly asymmetric: the inward force peaks at 0.097 N only 0.8 mm from rest,
  so the spring softens hard. The resonance bends down by about 4–5 Hz.
- A real thin patch that does not swamp the strip (PVDF) couples weakly: k² ≈ 0.003. A PZT-5A
  sheet of common thickness (0.127 mm) on the 0.08 mm strip would add bending stiffness of order
  10 kN/m against 0.4 kN/m from the strip. That figure is an order of magnitude only: the
  thin-patch method is outside its validity there, and gives a meaningless k² of 3.1. Either way,
  HV-1 cannot carry it as drawn. The transducer needs
  a design of its own.
