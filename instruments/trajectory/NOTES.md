# `trajectory`: point-mass flight with drag, wind and spin lift

A point of mass $m$ and frontal area $A$ flies under gravity $g$ (down $z$), quadratic drag
$-\tfrac{1}{2}\rho C_d A |v_r| v_r$ with $v_r$ the velocity relative to a steady wind, and an
optional Magnus lift. It is integrated with fourth-order Runge–Kutta at a fixed step; the landing
is found by linear interpolation inside the step that crosses the ground. Aim mode searches the
elevation (scan, then bisection) and corrects the azimuth for crosswind.

## What a second witness should check

The two known answers of 0.1.2 (vacuum 45° range, an aim with drag and crosswind that reaches its
target) cannot see any of these:

1. **The drag itself.** No case had a closed form with drag. A vertical fall from rest and a
   vertical shot both have exact solutions with quadratic drag.
2. **The aim angle.** The drag case only checked that the target was hit (miss < 0.5 mm), not that
   the angle is right. In vacuum the low and high arcs are closed forms. Aim searches only
   −45° to 85°, so a higher arc is not found.
3. **The Magnus term's units.** 0.1.2 used $\tfrac{1}{2}\rho C_L A\,(\omega\times v_r)$, which is a
   force only if $C_L$ is a length, while `cl_magnus` was declared dimensionless.
4. **A flight that never lands.** 0.1.2 reported the last point at `max_time_s` as the impact, with
   a range and flight time, as if it had landed.
5. **A start below the ground.** 0.1.2 "landed" it at once at ground height, at a point it never
   reached.
6. **The step.** `dt_s` outside 1e-5 to 0.05 s was clamped silently; a huge `max_time_s` had no
   limit. The landing interpolation is first order, so positions there carry an error of about
   $g\,dt^2/8$.
7. **A malformed vector.** A 2-element `target_m`, or none at all, was silently replaced by
   [5, 0, 0], and the shot reported `reachable: true` for a target nobody asked for. The same for
   `start_m`, `wind_mps` and `spin_rad_s`.
8. **An unreachable target.** 0.1.2 returned the readings of a 45° shot under `reachable: false`.
9. **The default area** ($10^{-4}$ m², used when neither area nor diameter is given) was not stated.

## Version 0.2.0 (11 December 2026): what changed

- **Magnus lift** is $\tfrac{1}{2}\rho C_L A |v_r|^2$ along $(\omega\times v_r)/|\omega\times v_r|$,
  with $C_L$ dimensionless; the spin gives the direction only. The same `cl_magnus` number now means
  something different, hence 0.2.0.
- **Not landed:** new reading `landed`. When false, `range_m`, `flight_time_s`, `impact_pos_m`,
  `impact_speed_mps` and `impact_energy_J` are null, with a warning.
- **Refused:** a forward start below `ground_z_m`, `dt_s` outside 1e-5 to 0.05 s, more than $10^7$
  steps (forward) or $2\times10^6$ (aim), negative density or gravity, an unknown mode.
- **Unreachable aim:** `elevation_deg` is null, with a warning.
- **Vectors:** `target_m` is required in aim mode (0.1.2 aimed at [5, 0, 0] when it was missing). A
  `start_m`, `target_m`, `wind_mps` or `spin_rad_s` that is not three numbers is refused (0.1.2
  used the default instead, without a word).
- A landing inside the very first step is now detected (it was skipped).
- Unchanged: the integrator, the drag, and every reading of a flight that lands without spin.

## Known answers (8 cases)

Closed forms computed with 30-digit mpmath before the run. Tolerances come from the method:
landing interpolation $\sim g\,dt^2/8 = 1.2\times10^{-6}$ m at $dt = 10^{-3}$ s.

1. Vacuum, 45°, 20 m/s: range $v^2/g$, apex $v^2/4g$, time $\sqrt2 v/g$. (0.1.2)
2. Aim with drag and crosswind hits [4, 1, 0.5] within 0.5 mm. (0.1.2)
3. Fall from rest from 100 m ($m = 0.01$ kg, $A = 10^{-4}$ m², $C_d = 0.47$, $\rho = 1.225$):
   $v_t = \sqrt{2mg/(\rho C_d A)} = 58.36579$ m/s, time $(v_t/g)\,\mathrm{arccosh}(e^{gh/v_t^2})
   = 4.735476$ s, impact speed $v_t\sqrt{1 - e^{-2gh/v_t^2}} = 38.61491$ m/s.
4. Same body straight up at 20 m/s: apex $\frac{v_t^2}{2g}\ln(1 + v_0^2/v_t^2) = 19.28315$ m.
5. Aim in vacuum, ground target at 10 m, 20 m/s: low arc $\tfrac12\arcsin(gx/v^2) = 7.095829°$,
   to $2\times10^{-5}$°. That bound is the landing error ($1.2\times10^{-6}$ m) over the
   sensitivity $dz/d\theta \approx 9.8$ m/rad, which is $7\times10^{-6}$°.
6. Aim in vacuum, high arc, target 10 m away and 3 m up:
   $\tan\theta = (v^2 + \sqrt{v^4 - g(gx^2 + 2yv^2)})/(gx)$, $\theta = 82.610507°$.
7. Magnus lift alone ($g = 0$, no drag, $C_L = 1$, spin across the flight): the lift
   $\tfrac12\rho C_L A v^2$ is a constant centripetal force, so the path is a circle of radius
   $2m/(\rho A C_L) = 163.2653$ m. A ground one radius below is crossed after a quarter turn:
   range $R$, time $\pi R/(2v) = 12.82283$ s, speed 20 m/s. Fails on 0.1.2 (other units).
8. Vacuum, 80°, 20 m/s, `max_time_s` 1: not landed, range null, height at 1 s
   $v\sin80° - g/2 = 14.79283$ m. Fails on 0.1.2 (it reported a landing).

## What it does not do

- Drag that changes with Mach or Reynolds number, wind gradients or gusts, a spin that decays, a
  lift coefficient that depends on the spin rate, a rotating or curved Earth.
