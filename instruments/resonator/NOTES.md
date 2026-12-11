# `resonator`: a base-excited vibration energy harvester

The model is Williams and Yates' linear one: a mass $m$ on a spring $k = m\omega_n^2$, with
mechanical damping $\zeta_m$ and electrical (harvested) damping $\zeta_e$, shaken at its base with
peak acceleration $A$ at frequency $\omega$. The relative displacement amplitude is

$|Z| = m A / \sqrt{(k - m\omega^2)^2 + (2\zeta m\omega_n\omega)^2}$, $\zeta = \zeta_m + \zeta_e$,

and the mean harvested power is $P = \tfrac{1}{2} c_e \omega^2 |Z|^2$ with
$c_e = 2\zeta_e m\omega_n$. At resonance with $\zeta_e = \zeta_m$ this is $m A^2/(16\zeta_m\omega_n)$.

## What a second witness should check

The three known answers of 0.1.2 (tuned matched power, the swing far below resonance, the
bandwidth to 2 %) cannot see any of these:

1. **Bandwidth outside the sweep.** 0.1.2 found the half-power band by scanning ±20 % of $f_n$ in
   801 steps. With heavy damping the band is wider than the scan and was clipped (15 Hz reported as
   10 Hz at $\zeta = 0.3$); with very light damping it is narrower than one step and was reported
   as 0. The default case was 1.25 % off.
2. **Unmatched damping.** No case had $\zeta_e \ne \zeta_m$, where the power is
   $\zeta_e m A^2/(4\zeta^2\omega_n)$.
3. **The velocity input.** RMS velocity is turned into acceleration at the source frequency,
   $A = \sqrt{2}\,v\,\omega$. No case used it. Both inputs given at once: 0.1.2 silently used the
   acceleration.
4. **Off resonance and off tune.** No case checked the power away from $f_n$, nor the detuned
   reading. The detuned run keeps the same base acceleration (not the same velocity).
5. **Bad inputs accepted.** `zeta_elec: "abc"` became "matched"; `detune_pct` of −150 gave a
   negative frequency; a power budget of 0 gave a null margin and a pass.
6. **Peak or RMS.** `swing_mm` is the peak amplitude of the relative motion, not RMS; the power is
   a mean. A caller feeding `swing_mm` to `fatigue` gets an amplitude, which is what it wants.
7. **`coupling_k2_needed`** is $4\zeta_e$, a rough rule (a weakly coupled piezo at its best
   resistive load reaches about $\zeta_e \approx k^2/4$). No published device checks it.

## Version 0.1.3 (11 December 2026): what changed

- **Bandwidth and peak power are closed forms**, exact for any damping. With $A$ fixed,
  $P(\omega) = \tfrac{1}{2} c_e m^2 A^2 / ((k/\omega - m\omega)^2 + c^2)$, so the peak is at
  $\omega_n$ exactly and the half-power points solve $m\omega^2 \mp c\omega - k = 0$, which are
  $c/m = 2\zeta\omega_n$ apart. Bandwidth $= 2\zeta f_n$. The default case now reads 1.0 Hz
  (was 0.9875 Hz).
- **Refused:** both vibration inputs at once, a negative vibration level, `zeta_elec` text other
  than "matched", `detune_pct` at or below −100, a power budget at or below 0.
- `power.csv` is unchanged (same 201 rows of the sweep).
- **Narrowed claim:** the summary now names the swing as an amplitude, says the off-tune power is
  at the same base acceleration, and calls the coupling a rough estimate with no published check.

## Known answers (7 cases)

Each value was computed with 30-digit arithmetic (mpmath) from the formulas above before the run.

1. Tuned, matched, $m = 0.01$ kg, $f_n = 25$ Hz, $\zeta_m = 0.01$, 0.5 m/s² RMS:
   $m A^2/(16\zeta\omega_n) = 198.94$ µW. (0.1.2)
2. At 0.25 Hz the swing is $A/\omega_n^2$ to $10^{-3}$. (0.1.2)
3. Bandwidth $2\zeta f_n = 1$ Hz, tolerance 2 % as in 0.1.2.
4. $\zeta_m = \zeta_e = 0.15$: bandwidth 15 Hz exactly, peak power 13.2629 µW. Fails on 0.1.2
   (10 Hz).
5. $\zeta_e = 0.03$, $\zeta_m = 0.01$: power 149.2078 µW, bandwidth 2 Hz.
6. 10 mm/s RMS at 25 Hz: $A = 2.22144$ m/s², power 1963.495 µW, swing 2.25079 mm, power 2 % off
   tune 991.4199 µW.
7. Source at 30 Hz on a 25 Hz harvester: 2.339749 µW, swing 0.0647476 mm.

## Sources

- C. B. Williams and R. B. Yates, "Analysis of a micro-electric generator for microsystems",
  Sensors and Actuators A 52 (1996) 8–11: the base-excited model and its power. Recalled, not
  re-opened for this version; every known answer here is a closed form of the model as written
  above.

## What it does not do

- Nonlinear springs, electrical circuits (rectifiers, storage), the coupling's back-action on the
  stiffness, or a broadband (random) source.
