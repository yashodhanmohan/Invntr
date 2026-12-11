# spectrum_fft: notes

## Version 0.1.3 (11 December 2026, issue #5)

The lab's convention for an angle (issue #5): it lies in $(-180°, 180°]$, and zero is $+0$. On
the cut of `atan2` (the angle of a negative real number) the answer is $+180°$ or $-180°$ by the
sign of a zero, or by rounding below the last digit of $\pi$. Both are the same direction, so it
is reported as $+180°$. Within about $10^{-13}$ degrees of the cut, either side can still come out
(for example $-179.99999999999997°$); that is decided by rounding, the same on every machine.

0.1.2 gave $-180°$ for a pure negative sine, $-A \sin(\omega t)$: the fitted cosine part was
rounding noise of $-6 \times 10^{-17}$, too small to move `atan2` off $-\pi$. Every other phase is
unchanged, bit for bit. The phases of the Nature 659 M87* replay (from $-172°$ to $29°$) are not
on the cut.

Known answer 13 sits on the cut: 16 exact samples of $-1.5 \sin(2\pi \cdot 4n/16)$ give 4 Hz,
amplitude 1.5, phase $+180°$. It fails on the 0.1.2 program (checked: $-180°$).
