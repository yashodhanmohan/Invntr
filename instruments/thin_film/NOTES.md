# thin_film: notes

## Version 0.1.3 (11 December 2026, issue #5)

The lab's convention for an angle (issue #5): it lies in $(-180°, 180°]$, and zero is $+0$. On
the cut of `atan2` (the angle of a negative real number) the answer is $+180°$ or $-180°$ by the
sign of a zero, or by rounding below the last digit of $\pi$. Both are the same direction, so it
is reported as $+180°$. Within about $10^{-13}$ degrees of the cut, either side can still come out
(for example $-179.99999999999997°$); that is decided by rounding, the same on every machine.

0.1.2 already gave $+180°$ for a bare substrate (known answer 1), but $-180°$ for the same
reflection through a half-wave layer, whose reflection coefficient is real and negative up to
rounding. Known answer 12 checks that case: $R_s = 0.04257999496095$ and phase $+180°$. It fails on
the 0.1.2 program (checked: $-180°$). Every other reading is unchanged.
