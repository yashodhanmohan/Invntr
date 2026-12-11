# `gear_train`: a standard external spur gear pair

Two involute spur gears of module $m$ with $z_1$ and $z_2$ teeth, standard (unshifted) full-depth
teeth: addendum $m$, dedendum $1.25m$, pressure angle $\alpha$. The instrument gives the geometry,
the transverse contact ratio, undercut and interference checks, the tooth forces from the torque on
gear 1, the plain Lewis bending stress and the Hertz contact stress at the pitch point.

## What a second witness should check

The two known answers of 0.1.2 (the 20/40 pair's geometry, a 10-tooth pinion's undercut) cannot see
any of these:

1. **The Lewis form factor.** 0.1.2 used a straight-line fit, $Y = 0.484 - 2.87/z$, called a fit of
   Shigley's Table 14-2. It is up to 6 % off the table (0.3405 against 0.322 at 20 teeth), so every
   bending stress was low by that much. It was also applied to any pressure angle and to fewer than
   12 teeth, where the table says nothing.
2. **The undercut boundary.** The rack-generation limit is $z < 2/\sin^2\alpha = 17.097$ at 20°.
   0.1.2 compared with the floor (17), so a 17-tooth pinion passed. Only the pinion was checked.
3. **Interference with the mating gear.** When a tip circle reaches past the other gear's tangent
   point on the line of action, the teeth interfere and the contact-ratio formula is meaningless.
   0.1.2 printed a number anyway.
4. **The contact stress.** No case checked it. It should equal the Hertz stress of two cylinders
   whose radii are the involute curvatures at the pitch point, $r_i \sin\alpha$.
5. **Inputs outside sense.** A pressure angle of 0° or 90°, a negative torque (gave contact stress
   0), Poisson's ratio of 0.5 or more. Teeth that come to a point before the tip circle.
6. **What the summary claimed.** "ISO/AGMA designer" and "exact involute profiles". No AGMA or ISO
   rating factor is applied, and the profile is 5 points per flank with a straight root.

## Version 0.2.0 (11 December 2026): what changed

- **Lewis:** $Y$ is Table 14-2 itself, linear between listed tooth counts (linear in $1/z$ from 400
  teeth to the rack). The bending stress is null, with a warning, for pressure angles other than
  20° or fewer than 12 teeth. New reading `lewis_bending_gear_MPa` is declared.
- **Undercut:** $z < 2/\sin^2\alpha$, no rounding, for both gears. New readings
  `undercut_pinion`, `undercut_gear`, `z_min_no_undercut`. `undercut_warning` is true if either is.
- **Interference:** new reading `interference`; when true, `contact_ratio` is null with a warning.
- **Pointed teeth:** a warning when the tooth thickness at the tip,
  $d_a(\pi/(2z) + \mathrm{inv}\,\alpha - \mathrm{inv}\,\alpha_a)$, is not positive.
- **Refused:** pressure angle outside 10° to 35°, $E \le 0$, $\nu$ outside 0 to 0.5, negative
  torque.
- **Narrowed claim:** the summary says standard teeth, no rating factors, and drawing-grade
  profiles. Readings that can be null make this 0.2.0.

## Known answers (7 cases)

Closed forms computed with 30-digit mpmath before the run, and Table 14-2 values read off the
page.

1. $m = 2$, $z = 20/40$, 20°: centre distance 60 mm, ratio 2, contact ratio
   $(\sqrt{r_{a1}^2 - r_{b1}^2} + \sqrt{r_{a2}^2 - r_{b2}^2} - a\sin\alpha)/(\pi m\cos\alpha)
   = 1.635186$, no undercut, $W_t = 50$ N. (0.1.2)
2. $z_1 = 10$ at 20°: undercut. (0.1.2)
3. Lewis, $z = 20/50$, $b = 10$ mm, $m = 2$: $Y = 0.322$ and $0.409$, so
   $50/(10 \cdot 2 \cdot 0.322) = 7.763975$ MPa and 6.112469 MPa. Fails on 0.1.2 (7.34).
4. Hertz for the pair of case 1, derived from Shigley Eq. 14-10 (two cylinders) with the normal
   load $W_t/\cos\alpha$ and curvature diameters $d_i\sin\alpha$, not from the AGMA $I$ factor the
   program uses: 202.0232 MPa. Radial force $W_t\tan\alpha = 18.19851$ N.
5. $z_1 = 17$ at 20°: undercut (17 < 17.097). Fails on 0.1.2.
6. 25°, $m = 1$, $z = 12/30$: no undercut (limit 11.198), contact ratio 1.394379, Lewis null,
   Hertz 595.9436 MPa, centre distance 21 mm.
7. $z = 6/100$, $m = 2$, 20°: the 100-tooth tip reaches 39.671 mm along the line of action, past
   $a\sin\alpha = 36.254$ mm: interference, contact ratio null.

## Sources

- R. G. Budynas and J. K. Nisbett, *Shigley's Mechanical Engineering Design*, 10th ed.,
  McGraw-Hill (2015), Ch. 14, from the publisher's free sample chapter
  (highered.mheducation.com, `Budynas_Chapter_14.pdf`), read 11 December 2026:
  - Table 14-2 (p. 730): Lewis form factor $Y$, 20°, full depth.
  - Eq. 14-8 (p. 731): $\sigma = K_v W_t/(F m Y)$; used with $K_v = 1$.
  - Eq. 14-10 and the text after it (p. 735): Hertz contact of two cylinders, adapted to gears
    with $F \to W_t/\cos\phi$ and $d \to 2r$, $r = (d/2)\sin\phi$.
- Undercut by a standard rack: the rack's addendum line ($m$ above the pitch line) must not pass
  the interference point, $r\sin^2\alpha$ below it, which gives $z \ge 2/\sin^2\alpha$. Derived
  here; it is the usual textbook limit.

## What it does not do

- Profile shift, helical or internal gears, tip relief, backlash, efficiency.
- AGMA 2001 or ISO 6336 ratings (dynamic factor, load distribution, geometry factor $J$, life
  factors).
- Different materials for the two gears.
