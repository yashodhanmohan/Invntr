# `fatigue`: infinite-life check under mean plus alternating stress

Given a mean stress $s_m$, an alternating stress $s_a$ and the part's ultimate ($S_u$), yield
($S_y$) and endurance ($S_e$) strengths, `fatigue` gives the safety factors of three mean-stress
rules and a first-cycle yield factor, and passes the part when the chosen rule and yield both meet
the required factor.

- Goodman: $1/n = s_a/S_e + s_m/S_u$
- Soderberg: $1/n = s_a/S_e + s_m/S_y$
- Gerber: $n\,s_a/S_e + (n\,s_m/S_u)^2 = 1$
- First-cycle yield: $n_y = S_y/(|s_m| + s_a)$

## What a second witness should check

The three known answers of 0.1.2 (pure alternating, one tensile case by hand, the per-mm input)
cannot see any of these:

1. **A compressive mean stress.** 0.1.2 used $|s_m|$, so compression was penalised exactly like
   tension. On the Goodman (Haigh) diagram the endurance line is flat on the compressive side: the
   fatigue factor there is $S_e/s_a$, for every rule. Only the yield check is symmetric.
2. **A missing yield strength.** 0.1.2 took $0.9\,S_u$ without saying so. For many steels
   $S_y/S_u$ is near 0.6, so the yield factor (and the pass) was overstated.
3. **Impossible strengths.** Yield or endurance above the ultimate strength (a units slip or a
   swap) was accepted.
4. **The Gerber root at a small mean stress.** The textbook form
   $n = (-b + \sqrt{b^2 + 4a})/(2a)$ cancels: at $s_m = 10^{-6}$ MPa it gave 0.
5. **Two ways of giving $s_a$ at once** (`alternating_MPa` and the per-mm pair): 0.1.2 silently
   used the first. A non-positive `required_factor` passed everything.
6. **The yield-governed fail.** No 0.1.2 case had a rule pass while yield fails, or a rule other
   than Goodman governing.
7. **Zero stress.** All factors are infinite; the readings are null and the part passes.

## Version 0.2.0 (11 December 2026): what changed

- **Compressive mean:** fatigue factors are $S_e/s_a$ for $s_m < 0$, with a warning. Yield and peak
  stress still use $|s_m|$.
- For a tensile or zero mean, Goodman, Soderberg, yield and peak stress are unchanged to the bit.
  Gerber with a tensile mean moves in the last bits (the new root form): case 6 reads
  2.3418747299222122, against 2.3418747299222127 on 0.1.2.
- **`yield_MPa` is required.** A missing one is refused with the reason (input contract change,
  hence 0.2.0). The inputs `mean_MPa`, `ultimate_MPa` and `endurance_MPa` are marked required too,
  as the program always needed them.
- **Refused:** yield or endurance above ultimate; `alternating_MPa` together with the per-mm pair;
  a negative per-mm stress or swing; `required_factor` at or below 0.
- **Gerber** uses $n = 2/(b + \sqrt{b^2 + 4a})$, $a = (s_m/S_u)^2$, $b = s_a/S_e$: the same root
  without cancellation.
- The three fatigue steps in `examples/` (the harvester recipes and the arena mount audit) give
  identical readings on 0.1.2 and 0.2.0 (both programs run on each step's inputs).

## Known answers (7 cases)

Worked by hand or in exact fractions before the run.

1. $s_m = 0$, $s_a = 100$, $S_e = 400$: every rule gives 4. (0.1.2)
2. $s_m = 300$, $s_a = 100$, $S_u = 1000$, $S_e = 400$, $S_y = 800$: Goodman $20/11$, Soderberg
   1.6, Gerber $20/9$, yield 2. (0.1.2)
3. $s_a$ from 200 MPa/mm times 0.5 mm. (0.1.2)
4. $s_m = -300$: every rule gives $400/100 = 4$, yield $800/400 = 2$, peak 400. Fails on 0.1.2
   (Goodman 1.818).
5. $s_a = 0$, $s_m = 500$: Goodman and Gerber $S_u/s_m = 2$, Soderberg and yield
   $S_y/s_m = 1.6$, pass at 1.5.
6. $s_m = s_a = 200$, $S_e = 600$, $S_u = 1000$, $S_y = 500$, rule Soderberg:
   $1/(1/3 + 2/5) = 15/11$ governs and fails; Goodman $15/8$; Gerber
   $2/(1/3 + \sqrt{1/9 + 0.16}) = 2.341874729922212$ (40-digit decimal arithmetic); yield
   $500/400 = 1.25$.
7. $s_m = 10^{-6}$, $s_a = 100$, $S_e = 400$: Gerber is $4 - 6.4\times10^{-17}$, so 4 in double
   precision. Fails on 0.1.2 (0).

## Sources

- R. G. Budynas and J. K. Nisbett, *Shigley's Mechanical Engineering Design*, Ch. 6 (fluctuating
  stress, Goodman, Soderberg, Gerber, first-cycle yield). Recalled, not re-opened for this version.
- Siemens, "The Goodman-Haigh Diagram for Infinite Life"
  (https://community.sw.siemens.com/articles/en_US/Knowledge/the-goodman-haigh-diagram-for-infinite-life),
  read 11 December 2026. Its words: "Project the endurance limit on the compression side" (to
  bound the infinite-life region; this instrument reads that as the horizontal line
  $s_a = S_e$), and "this yield envelope is symmetric around the Y-axis, and does not distinguish
  between compression and tension". The rule raises the safety factor under compression, so it
  matters which convention a user expects. Shigley's own statement of it was not re-opened (the
  publisher's Chapter 6 sample was not available).

## What it does not do

- Finite life (S-N curves), cumulative damage, multiaxial stress, notch sensitivity, or the
  Marin factors that turn a test-bar endurance limit into the part's.
- The compressive side is the usual flat-line convention. Some designers credit compression
  (a rising line); this instrument does not.
