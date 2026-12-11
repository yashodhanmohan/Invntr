# `servo_control`: PID position control of an inertia

The plant is $J\ddot\theta = \tau - b\dot\theta - \tau_L$ with the controller
$\tau = k_p e + k_i \int e\,dt - k_d \dot\theta$, $e = \theta_\mathrm{target} - \theta$, clamped to
$\pm\tau_\max$ (the integral stops growing while the torque is clamped and pushing the same way).
It is integrated with fourth-order Runge–Kutta at a fixed step from rest at $\theta = 0$.

## What a second witness should check

The two known answers of 0.1.2 (critically damped PD, overshoot at $\zeta = 0.5$) cannot see any of
these:

1. **Settling when it never settles.** 0.1.2 reported the last time outside the 2 % band, which is
   the end of the run when the response is still outside it, as if it had settled.
2. **"Steady-state" error.** It is the error at the end of the run. A load torque under PD control
   leaves $\tau_L/k_p$, and only integral action removes it. No 0.1.2 case had a load.
3. **$\omega_n$ and $\zeta$ with integral action.** 0.1.2 printed the PD formulas for any $k_i$;
   with $k_i \ne 0$ the loop is third order and those numbers describe nothing. They also ignore
   saturation.
4. **The step size.** `dt_s` outside 1e-5 to 0.01 s was clamped without a word, so the run did not
   use the step asked for. A very long run had no step limit.
5. **Rise time, settling time and energy** were never checked against closed forms. Their
   accuracy is limited by the step (rise and settling are sampled at step times; the energy uses a
   rectangle rule).
6. **A negative target.** The overshoot uses the sign of the target; no case had one.
7. **Gain units.** 0.1.2 declared $k_p$, $k_i$, $k_d$ dimensionless. They are N m/rad,
   N m/(rad s) and N m s/rad.

## Version 0.2.0 (11 December 2026): what changed

- `settling_time_2pct_s` is **null** when the run ends outside the ±2 % band round the target, with
  a warning. New reading `settled` (null for a zero target).
- `closed_loop_wn_rad_s` and `closed_loop_zeta` are **null** when $k_i \ne 0$ or $k_p \le 0$. A
  warning says when the torque saturated.
- `dt_s` outside 1e-5 to 0.01 s is **refused** (was clamped); more than $2\times10^7$ steps is
  refused; negative viscous damping is refused; a response that becomes infinite is refused with
  the time it happened.
- Gain units corrected. Outputs that can now be null and the changed input units make this 0.2.0.
- Unchanged: the integrator, the controller and every reading of a run that settles.

## Known answers (7 cases)

All closed forms, worked before the run (roots and constants with 30-digit mpmath).

1. $J = 1$, $k_p = 100$, $k_d = 20$: $\omega_n = 10$, $\zeta = 1$, no overshoot, no error. (0.1.2)
2. $k_d = 10$: $\zeta = 0.5$, overshoot $e^{-\pi/\sqrt3} = 16.303$ %. (0.1.2)
3. Case 1 with a 10 N m load: final error $\tau_L/k_p = 0.1$ rad; the transient $(1+10t)e^{-10t}$ is
   $4\times10^{-8}$ at 2 s. Since 0.1 rad is outside the 2 % band, `settled` is false.
4. Case 1's step response is $1 - (1+x)e^{-x}$, $x = \omega_n t$. Rise time 10→90 % is
   $(x_{0.1} - x_{0.9})/10 = 0.3357909$ s and settling is $x_{0.02}/10 = 0.5833922$ s, where
   $(1+x)e^{-x} = 0.9, 0.1, 0.02$. Tolerance one step (5e-4 s), since both are sampled at step
   times.
5. Case 1's energy: $\omega = \omega_n^2 t e^{-\omega_n t}$ rises to $\omega_n/e$ and falls back,
   so $\int|\tau\omega|dt = J\omega_\max^2 = J\omega_n^2/e^2 = 13.53353$ J. Run at $dt = 10^{-5}$
   s; the rectangle rule's error is at most $dt$ times the total variation of $\tau\omega$
   ($0.31\,J\omega_n^3 = 310$ W), so 3e-3 J: tolerance 3e-4 relative.
6. Case 2 with target −2 rad: overshoot 16.303 %, final −2 within 1e-5 (the envelope
   $2e^{-5t}/\sqrt{3/4}$ is $5\times10^{-9}$ at 4 s).
7. $k_i = 100$ with the load of case 3: $s^3 + 20s^2 + 100s + 100$ has its slowest root at
   $-1.3305$, so after 15 s the error is below $10^{-6}$; $\omega_n$ and $\zeta$ are null.

Two of the new cases were wrong as first written, and were corrected in their design, not their
tolerance:

- Case 3 first expected `settled` true. That contradicts the band's definition (round the target).
- Case 6 first ran 2 s with a 1e-5 tolerance, but the envelope there is $1.0\times10^{-4}$. It now
  runs 4 s.

## What it does not do

- Motor electrical dynamics, gear backlash, friction other than viscous, sensor noise, discrete
  (sampled) control. Settling is measured round the target, not round the final value.
