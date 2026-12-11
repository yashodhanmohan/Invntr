# fit: notes

## Version 0.4.0 (11 December 2026, issue #5): what changed for a user of 0.3.1

`fit` works out the model in complex numbers, so that the imaginary part gives each derivative
exactly (the complex step). Three faults sat where that meets the cut of the complex logarithm,
the negative real axis, where `atan2(±0, x < 0)` is $\pm\pi$ by the sign of a zero.

- **A parameter inside `abs` was never fitted.** `abs` kept the real part and dropped the
  derivative, so the fit saw no slope, stopped and warned "the fit does not depend on one or more
  parameters". Now `abs(f)` carries the derivative $\mathrm{sign}(f) f'$. At $f = 0$ exactly (the
  kink) it uses the derivative from the right, $|f'|$, whatever the sign of the zero.
- **sqrt, log and non-whole powers of a negative number answered.** $\sqrt{-1}$ gave
  $6 \times 10^{-17}$ (the real part of $i$), $\log(-1)$ gave 0, $(-8)^{1/3}$ gave 1. The model is
  real, so these now have no value (NaN): the fit refuses to start ("the model is not finite at
  the starting values (first at x = ...)") or, during the iterations, does not take that step.
  A fit that stops because every further step leaves the model's domain sits on the edge of
  the domain, not at a minimum: it is then not converged, and its first warning says so (the
  undamped Gauss-Newton step from the answer goes where the model has no value). Found by a
  second independent reader: `sqrt(a - x)` on $y = \sqrt{\max(3 - x, 0)}$ ended at
  $a = 5.000000000000047$, converged, with a standard error of $3.9 \times 10^{-7}$ and no warning.
- **A whole power above 16 of a negative number had a wrong derivative.** Such a power went
  through the complex log of a negative number, and the rounding of $\sin(n\pi)$ was read as a
  slope of order $10^{20}$. It is now taken as $(-1)^n |x|^n$, away from the cut. Powers up to 16
  were and are exact products.

Three more were found by an independent review on 12 December 2026 and fixed in the same
0.4.0, which had not been released:

- **A parameter inside `arctan` was never fitted.** `arctan` was built from $\log((1 + iz)/(1 - iz))$,
  and adding the step ($10^{-30}$ times a derivative) to 1 lost it. Now
  $\arctan(x + i x') = \arctan x + i x'/(1 + x^2)$.
- **`tanh` overflowed.** It was built from $e^{2z}$, which overflows past $z = 354.9$, so
  `a*tanh(400*x)` was refused at the start. Now $\tanh x + i x'/\cosh^2 x$, which does not
  overflow.
- **Division overflowed.** The quotient was formed through $|b|^2$, which overflows for
  $|b| > 1.3 \times 10^{154}$ and underflows below $10^{-154}$: `a*x*1e200/1e200` was not finite.
  Now the divisor is first scaled by a power of two near $1/|b|$. That scaling is exact, so the
  result has the old formula's bits wherever every one of its intermediate numbers was normal or
  zero (a second reader found no difference in 20 million random pairs). Where the old formula
  already underflowed, the imaginary part can differ: $(10^{100} + 0i)/(10^{10} + 10^{-300} i)$
  gave $-10^{-220}$ and now gives $-9.999999999999852 \times 10^{-221}$, which is the better
  value. (A first try rounded $a/b$ once instead; it moved the iteration count of four fits in
  the paper replays, so it was not kept.) Division by exactly 0 now gives the real quotient's
  infinity, as $a/0$ does in floating point, where it gave "not a number".

When a model is not finite at the starting values, the hint now names the cause: an infinite
value (a division by 0, or an overflow) or a value that is not a number. A derivative with no real
value (a fitted exponent on a negative base, `x^a` with $x < 0$) is named as such; 0.4.0 before
that said "the fit does not depend on one or more parameters", which was not true.

## Every function, at its awkward points

The imaginary part of every number here is the step ($h = 10^{-30}$) times a derivative, so each
function needs to be right only to first order in it. Checked one by one for 0.4.0:

| In the model | Value and derivative | At its awkward points |
|---|---|---|
| `+`, `-`, `*`, `-x` | exact complex arithmetic | none |
| `/` | $((a b + a' b') + i (a' b - a b'))/(b^2 + b'^2)$, the divisor scaled by a power of two first | division by 0: infinite ($0/0$: not a number), refused at the start with the hint that names it; huge and tiny divisors no longer overflow |
| `x^n`, whole $|n| \le 16$ | exact products, so exact derivatives | $0^n$ for $n < 0$: no value |
| `x^p`, $x > 0$ | $e^{p \ln x}$, derivative through the complex log, also in $p$ | overflow: infinite |
| `x^n`, $x < 0$, whole $n$ | $(-1)^n |x|^n$, away from the cut | — |
| `x^p`, $x < 0$, $p$ not whole | no value (NaN) | refused, or the step is not taken |
| `x^p`, $x < 0$, $p$ fitted | the value where $p$ is whole; the derivative in $p$, $x^p \ln x$, has no real value | the fit says "the derivative with respect to p has no real value" and does not converge |
| `x^p`, $x = 0$ exactly | $0$ for $p > 0$, $1$ for $p = 0$, no value for $p < 0$ | **domain edge**: for $0 < p < 1$ the true slope is infinite; when the base is 0 but its step is not, the derivative comes out finite but huge (about $10^{15}$) |
| `sqrt` | as `x^0.5` | as above |
| `exp` | $e^x$, exact | overflows past 709.78: infinite, refused with the overflow hint |
| `log`, `log10` | real logarithm, derivative $x'/x$ | no value at $x \le 0$ |
| `sin`, `cos` | exact | none |
| `tan` | `sin/cos` | large near the poles but never infinite, since no double is exactly $\pi/2$: $\tan$ of the double nearest $\pi/2$ is $1.6 \times 10^{16}$ |
| `tanh` | $\tanh x$; $x'/\cosh^2 x$ | no overflow; past $|x| \approx 355$ the derivative is 0, as it is to every digit |
| `arctan` | $\arctan x$; $x'/(1 + x^2)$ | none |
| `abs` | $|x|$; $\mathrm{sign}(x)\, x'$ | **kink** at $x = 0$: the derivative from the right, $|x'|$, whatever the sign of the zero |

### The limits of a fixed step

The step is fixed at $h = 10^{-30} \max(|p|, 1)$ for a parameter $p$. A derivative is right only
while the step is far smaller than the parameter and the step times every derivative inside the
model stays far from both 1 and the smallest numbers a double holds. A second independent reader
measured where that fails (12 December 2026; each agrees with the arithmetic):

- `x/a` at $a = 6.6 \times 10^{-34}$: the step is larger than $a$, and the derivative comes out
  about $-10^{60}$ where it is $-2.3 \times 10^{66}$.
- `sin(a*x)` at $a = 1$, $x = 10^{300}$: the imaginary part is $10^{270}$, $\sinh$ of it
  overflows, and the derivative is $-\infty$ where the value is finite.
- `exp(a*x)` at $x = -700$: $e^{-700}$ times the step underflows, so the derivative is $-0$
  where it is $-6.9 \times 10^{-302}$.
- `log(a*x)` at $x = 10^{-320}$: the step underflows, so the derivative is 0 where it is 1.

Small parameters fail earlier, at the stopping test: a step smaller than $10^{-14} \max(|p|, 1)$
counts as no step. So `x/a` with true $a = 2 \times 10^{-25}$ stops after 3 evaluations, not
converged, and `exp(-a*x)` with $a = 2 \times 10^{-28}$ stops not converged (both checked here);
the same fits with the parameter rescaled (`x/(a*1e-25)`) converge. **Rescale any parameter
smaller than about $10^{-14}$.** 0.3.1 behaved the same; this is not new, but it is now written
down.

Not done: scaling the step and the stopping test by each parameter's own size would remove these
limits for small parameters. It would also change the number of evaluations of fits already
recorded in the paper replays, so it is left for a version of its own.

So "exact to rounding" in the summary holds at ordinary scales, except at the kink of `abs`, at a
non-whole power below 1 of exactly 0, and outside the limits above.

## What 0.4.0 changes in the Nature 659 M87* replay

Checked by an independent reader on 12 December 2026, and again here with the final 0.4.0:

- Steps 12 to 14 of `examples/papers/nature-659-m87` fit `v0 * abs(...)`. With 0.3.1 they stopped
  at the starting diameter, 42.0 μas, not converged. With 0.4.0 they converge to 47.84, 43.45 and
  42.67 μas, and the residual sum of squares falls: 0.047939 → 0.030952, 0.029745 → 0.027863,
  0.043410 → 0.042328. The reviewer's own least-squares fit agrees to about 7 digits.
- The model's meaning did not change: only the derivative of `abs` is new.
- No published finding used those steps. The headline diameters come from steps 18 to 20 (the
  smooth model, 47.84, 43.45, 42.65), which are unchanged byte for byte with the final 0.4.0.
- The recipe file itself still holds the old readings and pins `fit` 0.3.0. It is updated
  separately.

**Needs a kernel newer than 0.2.3.** One known answer is a refusal case (`expect_refusal`),
which Invntr 0.2.3 cannot read: it refuses to admit or install this version. So this version
cannot be listed on the registry until the next kernel release; the earlier version stays as it is.

## Known answers (12 cases)

1. to 4. Unchanged from 0.3.1.
5. `abs(a*x)` on $y = |2x|$: $a = 2$, RSS 0. 0.3.1 left $a$ at 1.
6. `a*(x-5)^18` on $y = 3(x-5)^{18}$, with $x - 5$ negative at two points: $a = 3$. 0.3.1 left
   $a$ at 1 with an RSS of $5.5 \times 10^{11}$.
7. `sqrt(a - x)` from $a = 1$ at $x = 2$: refused. 0.3.1 answered.
8. `arctan(a*x)` on $y = \arctan(2x)$, data rounded correctly to doubles (300-bit mpmath): $a = 2$,
   RSS 0. The first data had $\pm 1.1071487177940906$, one unit in the last place above the
   correctly rounded $\arctan 2$ (the Mac's maths library's value); fixed.
9. `a*tanh(400*x)` on $y = 2\tanh(400x)$, with arguments up to 800, data rounded correctly: $a = 2$,
   RSS 0.
10. `a*x*1e200/1e200` on $y = 3x$ (a constructed edge): $a = 3$.
11. `sqrt(a - x)` on $y = \sqrt{\max(3 - x, 0)}$ from $a = 6$: stops on the edge $a = 5$ with RSS
    4.1330774, not converged, with the edge warning.
12. `x^a` on $y = x^2$ at $x = -3, -2, -1$: not converged, and the derivative's warning.

Each was fixed by hand before the new program ran. Cases 5 to 7 fail on the 0.3.1 program, cases
8 to 10 on 0.4.0 as first written, and cases 11 and 12 on 0.4.0 as of the second review (checked).
