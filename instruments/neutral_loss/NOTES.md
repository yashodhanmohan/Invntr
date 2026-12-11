# `neutral_loss`: screen an MS2 spectrum for common neutral losses

For each fragment the instrument works out the observed loss, precursor m/z minus fragment m/z,
and lists every loss in its table within `tol_da` of it. Precursor and fragments are taken as
singly charged (positive or negative). Fragments less than 0.5 below the precursor, or above it,
are not screened.

The table holds 28 losses: small molecules ($\mathrm{H_2O}$, $\mathrm{NH_3}$, CO,
$\mathrm{CO_2}$, HCN, ...), sulfur and phosphorus losses ($\mathrm{SO_2}$, $\mathrm{SO_3}$,
$\mathrm{HPO_3}$, $\mathrm{H_3PO_4}$) and sugar losses (pentose, deoxyhexose, hexose,
glucuronide). It is this lab's choice of common losses, not a published list. Each mass is now
computed from its formula with NIST monoisotopic atom masses.

**The top loss** is the match on the most intense matching fragment. Among matches of equal
intensity (two losses matching one fragment, or two fragments equally intense) it is the one
closer in mass; if still tied, the first found (peak order, then table order).
`top_loss_ambiguous` is true when another loss also matches the top fragment.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Masses from the formulas.** 0.1.2 carried masses rounded to 6 decimals. They are now computed
  from NIST atom masses; the largest change is 5.7e-7 Da ($\mathrm{H_3PO_4}$). `exact_loss_Da`
  and `error_mDa` change in the last digits; which losses match changes only for a fragment
  within 5.7e-7 Da of the tolerance edge.
- **The top loss is the closer one.** $\mathrm{SO_3}$ and $\mathrm{HPO_3}$ differ by 0.0095 Da,
  inside the default tolerance of 0.01 Da, so one fragment can match both. 0.1.2 then named the
  later table row, $\mathrm{HPO_3}$, even when $\mathrm{SO_3}$ was closer (known answer 3).
- **New output:** `top_loss_ambiguous`.
- **Refused, where 0.1.2 gave a number:**
  - a peak that is not [m/z, intensity], has a non-number in it, an m/z at or below 0 or a negative
    intensity (0.1.2 skipped it without saying so);
  - a precursor m/z at or below 0, and a tolerance at or below 0 (0.1.2 gave no matches).

## What a second witness should check

1. **The choice of losses.** The table is not taken from a published list, and its names are
   loose ("ketene / acetyl", "sulfate (SO3)"). A witness should compare it with a published
   table of common losses and say what is missing (for example $\mathrm{CH_3}^\bullet$ radical
   losses, $\mathrm{NH_2CHO}$, $\mathrm{C_2H_4O_2}$ sugar cross-ring losses).
2. **The table masses.** Only four losses ($\mathrm{H_2O}$, $\mathrm{SO_3}$, $\mathrm{HPO_3}$,
   hexose) are reached by a known answer, and none with N, F or Cl. All 28 were checked another
   way: `check/expected.py` recomputes them from NIST atom masses (largest difference from the
   0.1.2 table 5.7e-7 Da), and `check/table_diff.py` compares them with the 0.2.0 program's
   `exact_loss_Da` from one run (28 of 28 within 2.8e-14 Da). The program's atom masses for H, C,
   N, O, F, P, S and Cl equal NIST's (checked by eye against the downloaded page).
3. **Charge.** Everything assumes charge 1. A doubly charged precursor gives losses half the
   true size, and the instrument will match them to the wrong formulas without warning.
4. **Isobaric losses inside the tolerance.** At 0.01 Da, $\mathrm{SO_3}$/$\mathrm{HPO_3}$ is the
   only pair in the table that can both match one fragment (the next closest pairs,
   CO/$\mathrm{C_2H_4}$ and ketene/propene, are 0.036 Da apart). A wider tolerance makes more
   pairs ambiguous; the flag only looks at the top fragment.
5. **A loss is not proof.** A fragment matching a loss by mass says nothing about whether that
   loss happened. Combinations (two losses in a row) are not screened.

## Known answers (5 cases)

Cases 2-5 were fixed before the 0.2.0 code ran, by `check/expected.py` (NIST masses, 40-digit
decimals). On the 0.1.2 binary cases 2, 3 and 4 fail: 2 and 4 on the 6-decimal masses (for water,
error −0.000316 mDa against 0), 3 on the top loss (HPO3 against SO3); case 5 passes.

1. Aspirin $[M-H]^-$ 179.035 with fragments 137.0244 and 161.0244: ketene and water, top ketene
   (kept from 0.1.2).
2. Precursor 300, fragment $300 - 18.01056468403$: water, error 0.
3. A loss of 79.96: $\mathrm{SO_3}$ (+3.18497 mDa) and $\mathrm{HPO_3}$ (−6.33089 mDa) both match;
   the top is $\mathrm{SO_3}$, flagged ambiguous.
4. Precursor 343.123: hexose to 181.0707 (intensity 50, −0.52342 mDa) and water to 325.1124
   (intensity 100): top water; the peak at 343.5 is above the precursor and not screened.
5. A loss of 17.0 at 0.01 Da: nothing matches ($\mathrm{NH_3}$ is 17.0265).

## Sources

- NIST, "Atomic Weights and Isotopic Compositions for All Elements",
  https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all
  (downloaded 11 December 2026).
- No code was read from any other implementation.
