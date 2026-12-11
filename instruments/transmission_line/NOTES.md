# transmission_line: notes

## Version 0.1.3 (11 December 2026, issue #5)

The lab's convention for an angle (issue #5): it lies in $(-180°, 180°]$, and zero is $+0$. On
the cut of `atan2` (the angle of a negative real number) the answer is $+180°$ or $-180°$ by the
sign of a zero, or by rounding below the last digit of $\pi$. Both are the same direction, so it
is reported as $+180°$. Within about $10^{-13}$ degrees of the cut, either side can still come out
(for example $-179.99999999999997°$); that is decided by rounding, the same on every machine.

0.1.2 gave $+180°$ for $\Gamma$ of a short circuit but $-180°$ for $\Gamma_{in}$ of the same short
seen through a half-wave line, which repeats it. Known answers 10 and 11 check two such cases (a
short through $\lambda/2$, and 100 Ω through $\lambda/4$, where $\Gamma_{in} = -1/3$). Both fail on
the 0.1.2 program (checked: $-180°$). The positions of voltage maxima and minima and the stub
position were not affected: they are taken modulo half a wavelength.
