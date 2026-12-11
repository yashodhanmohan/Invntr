# uncertainty: notes

## Version 0.2.0 (11 and 12 December 2026, issue #5): atan2 in a formula

### One convention on the cut

`atan2(y, x)` reads a zero `y` of either sign as $+0$, so an angle exactly on the cut ($y = 0$,
$x < 0$) is $+\pi$. 0.1.2 gave $-\pi$ for `atan2(-v, w)` with $v = 0$, and $+\pi$ for `atan2(v, w)`.

### When Monte Carlo draws cross the cut

The angle of a call whose draws land on both sides of the cut ($y < 0$ for some, $y \ge 0$ for
others, with $x < 0$) jumps by $2\pi$ between draws. Whether that matters depends on what the
formula does with the angle.

**The rule, as it is.** On every draw where a call's $x$ is negative, the formula is evaluated
twice more: with that one call's angle set to $+\pi$ and to $-\pi$, and everything else as drawn
(every other `atan2` call, and every other use of the same quantities). For a call whose draws
cross its cut, the run is refused when those two results differ by more than $10^{-6}$ of the
result's Monte Carlo spread, after allowing 16 units in the last place of the larger of the two
for rounding. Otherwise it is answered. A single draw on the far side of the cut is enough.

- **Answered** (the result is the same with the angle at $+\pi$ and at $-\pi$):
  `cos(atan2(v, w))`, `sin(2*atan2(v, w))`, `abs(atan2(v, w))`, `cos(atan2(v, w)/2)`,
  `sin(atan2(v, w)) + 0.5*cos(3*atan2(v, w))`, `log(pi - abs(atan2(v, w)))`.
- **Refused, and rightly** (the result itself jumps; its mean, spread and interval would
  describe a two-humped mixture, and the refusal names the two values): `atan2(v, w)`,
  `atan2(v, w)/2`, `tan(atan2(v, w)/2)`, `atan2(v, w) - atan2(-v, w)` (that is $2\theta$, which
  jumps by $4\pi$), `t0 + atan2(v, w)/(2*pi*1000)` with $t_0 = 1.7 \times 10^9 \pm 10^{-3}$, and
  `f0 + atan2(v, w)/(2*pi)` with $f_0 = 2 \times 10^{14} \pm 0.3$. The last two jump by far less
  than their own size, but by about their own spread.
- **Refused although continuous: the limit of the rule.** The rule moves one call at a time and
  keeps every other use of the crossing quantity as drawn. So it cannot see two calls cross
  together, nor a factor that is 0 just where the angle jumps. With $v = 0 \pm 0.1$,
  $w = -2 \pm 0.1$, $w_2 = -3 \pm 0.1$, these continuous formulas are refused, though 0.1.2
  answered them correctly:
  - `atan2(v, w) - atan2(v, w2)` (0.1.2: $y = 0$, $u_c = 0.016667$, Monte Carlo spread 0.016868);
  - `atan2(v, w)*v`;
  - `atan2(v, w) - atan2(v, w)` and `atan2(v, w) + atan2(-v, w)` (both always 0).

  Refusing is the safe direction. A test that moved every call that crosses with the same draw,
  together, would need to know which calls' $y$ is the same quantity, which a general formula
  does not say. The refusal's hint gives these examples. Write such a formula without the cut
  where you can (for example `atan2(v*w2 - v*w, w*w2 + v*v)` for the difference of the two angles above: it is
  answered with $y = 0$, $u_c = 0.016667$, spread 0.016868, the numbers 0.1.2 gave for the original).
- **A call whose draws stay on one side** is not checked: `atan2(a, b) - atan2(c, d)` with one
  angle near $+3\pi/4$ and the other near $-3\pi/4$ is answered.
- **Near the edge of the rule, the seed decides.** One draw across the cut is enough to refuse.
  So `atan2(v, w)` with $v = 0.44 \pm 0.1$, 4.4 standard uncertainties from the cut, is answered
  with seeds 1, 3 and 5 and refused with seeds 2, 4 and 6 (about one draw in 200000 crosses).
  Refusing is right there: a second independent reader found 0.1.2's spread 4 to 8 % too large on
  such seeds, while it said the Monte Carlo agreed with the GUM.
- **$x = -0$ exactly** is not checked: the test is $x < 0$. That point is the origin, where the
  angle has no direction, not the cut.

**The rounding allowance.** If the result is continuous at the cut, its two values there are equal
before rounding, and each carries the rounding of the operations that form it: half a unit in the
last place of the result per operation where the result's own size dominates. 16 units in the
last place of the larger value allows 16 such operations on each side. A first version allowed
$10^{-12}$ of the result's size instead, which hid real jumps in large results: it answered both
`t0 + ...` and `f0 + ...` above (`t0`: the jump of $10^{-3}$ was under the allowance of
$1.7 \times 10^{-3}$; the mean came out $1699999999.9999993$ where it is about $t_0 + 5 \times 10^{-4}$,
and the spread was about 11 % too large). Found by a second independent reader on 12 December
2026; fixed here. Two equal values count as no jump, also two equal infinities (as
`log(pi - abs(atan2(v, w)))` gives on both sides); a value against no value is a jump.

What this means next to 0.1.2:

- 0.1.2 answered every formula. Where the result jumps, its numbers were the statistics of the
  mixture (for `atan2(v, w)` with $v = 0 \pm 0.1$, $w = -2 \pm 0.1$: a mean near 0 for an angle
  near $\pi$).
- Where the result is continuous and the rule sees it, 0.2.0 gives the same bytes as 0.1.2
  (checked for the five answered formulas of the first list). Where the result is continuous but
  the rule cannot see it (the third list), 0.2.0 refuses what 0.1.2 answered correctly.

Limits of the check:

- It looks only at the cut of `atan2` (the negative $x$ axis), on the draws made. At a kink on the
  cut (`abs(atan2(v, w))`, `cos(atan2(v, w)/2)`) the GUM sensitivity is 0, so $u_c$ says 0 and the
  Monte Carlo result is the one to read (the run says when the two disagree).
- A pole of the formula's own at the cut (as in `tan(atan2(v, w)/2)`) shows up as a jump and is
  refused there.
- A continuous result whose two sides differ by more than 16 units in the last place through
  cancellation inside the formula would be refused. Not seen.

Formulas without `atan2` give the same bits as in 0.1.2. Measured: every `uncertainty` step of
the four paper replays and the `hh70` claim check (128 steps) gives the same bytes as 0.1.2.

**Needs a kernel newer than 0.2.3.** Four known answers are refusal cases (`expect_refusal`), which
Invntr 0.2.3 cannot read: it refuses to admit or install this version. So this version cannot be
listed on the registry until the next kernel release; the earlier version stays as it is.

## Known answers on the cut (11 to 19)

11. `atan2(-v, w)` with $v = 0$ exactly: $y = \pi$, $u_c = 0$; spread 0 up to $1.4 \times 10^{-10}$.
12. `atan2(v, w)` across the cut: refused.
13. `atan2(a, b) - atan2(c, d)`, each on its own side: $3\pi/2$, $u_c = 0.01$.
14. `cos(atan2(v, w))` across the cut: answered, $y = -1$, $u_c = 0$, mean $-0.998748$, spread
    $1.7745 \times 10^{-3}$ (the derivation is in the case's name).
15. `sin(2*atan2(v, w))` across the cut: answered, $y = 0$, $u_c = 0.1$.
16. `abs(atan2(v, w))` across the cut: answered, $y = \pi$, mean $3.10167$.
17. `atan2(v, w)/2` across the cut: refused, the result jumps.
18. `t0 + atan2(v, w)/(2*pi*1000)`, $t_0 = 1.7 \times 10^9$: refused, a jump of $10^{-3}$.
19. `f0 + atan2(v, w)/(2*pi)`, $f_0 = 2 \times 10^{14}$: refused, a jump of 1.

Each was worked by hand before it ran. Which build each one fails on (checked):

- 11, 12 and 17 fail on 0.1.2: it answered $-\pi$ for 11, and answered 12 and 17.
- 13 fails on the first guard of 0.2.0 that kept one record for the whole formula.
- 14 to 16 fail on 0.2.0 as first written, which refused every crossing.
- 18 and 19 fail on 0.2.0 as of the first review, whose rounding allowance was $10^{-12}$ of the
  result's size.
