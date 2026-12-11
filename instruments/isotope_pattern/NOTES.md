# `isotope_pattern`: masses and isotope envelope of a formula

## Formula mode

From a plain formula (element symbols and counts; no brackets, charges or hydrates) of the 19
supported elements (H, B, C, N, O, F, Na, Mg, Si, P, S, Cl, K, Ca, Fe, Zn, Se, Br, I):

- **`exact_mass_Da`**, the monoisotopic mass: each element's most abundant isotope.
- **`avg_mass_Da`**: standard atomic weights (see "Average masses" below).
- **`rdbe`** $= 1 + \sum_i n_i (v_i - 2)/2$ with valence 4 for C and Si, 3 for N, P and B, 2 for O,
  S, Se, Mg, Ca, Fe and Zn, 1 for H, the halogens, Na and K. A half-integer RDBE means a radical
  or an ion.
- **`nominal_mass`**: the sum of the mass numbers of the most abundant isotopes;
  `nitrogen_rule_even_nominal` says whether it is even.
- **The envelope.** Peaks are numbered by nominal mass offset from the **lightest**
  isotopologue (every atom its lightest isotope). For most organic formulas that is the
  monoisotopic peak; for B, Fe and Se it is not, and `monoisotopic_offset` says where the
  monoisotopic peak is (iron: offset 2). Each peak has its probability, its abundance-weighted
  mean exact mass (`mass_Da`), and its intensity relative to the **most abundant peak of the whole
  envelope** (`most_abundant_offset`), even when that peak is past the ones listed.
  `approx_mass_Da` is the lightest isotopologue's mass plus $k \times 1.003355$ (the $^{13}$C
  spacing), as in 0.1.2; use `mass_Da`.
- Every isotope with a representative abundance on the NIST page is included (for example
  $^{36}$S, $^{58}$Fe, $^{67}$Zn, $^{74}$Se, $^{76}$Se, $^{77}$Se, $^{40}$K, all six Ca isotopes).

## Target-mass mode

From a neutral mass up to 1500 Da: every formula $\mathrm{C}_c\mathrm{H}_h\mathrm{N}_n\mathrm{O}_o$
with $c \ge 1$, a whole RDBE of 0 or more (an even-electron neutral), and a mass within `tol_ppm`
of the target. `candidate_count` counts them all; the 20 closest are listed (ties in order of
c, h, n, o). No other element is tried, and no chemical rule beyond RDBE is applied.

## Average masses

The average masses are the IUPAC 2007 standard atomic weights that 0.1.2 used (recalled, not
re-opened), except selenium, now 78.971 as on the NIST page (CIAAW 2013; 0.1.2 had 78.96), and
fluorine, now 18.998403163 as on the NIST page (0.1.2 had 18.9984032, outside the page's
uncertainty of $6 \times 10^{-9}$). For
the elements CIAAW gives as an interval (H, B, C, N, O, Mg, Si, S, Cl, Br), each value lies
inside the NIST page's interval, and each single value inside its stated uncertainty
(`check/table_check.py`).

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **The recipe readings are unchanged, bit for bit.** H2 (max_isotopes 3) and C9H8O4
  (max_isotopes 5), the two steps in `examples/papers/nature-659-h2` and `examples/arena/xrd-ms-audit`,
  give every 0.1.2 reading identical (and C6H5Cl too).
- **Complete isotope tables.** 0.1.2 kept at most 2-4 isotopes per element: its Se abundances
  summed to 0.821, Zn to 0.954, Ca to 0.990, Fe to 0.997; $^{36}$S and $^{40}$K were missing. Any
  formula with S, K, Ca, Fe, Zn or Se now has a different envelope past its first peaks (caffeine
  with S: M+4 0.0430 % → 0.0535 %).
- **The lightest isotopologue is offset 0, and labelled so.** 0.1.2 put the lightest isotope at
  offset 0 but labelled it with the monoisotopic mass: Fe offset 0 ($^{54}$Fe, 53.94) was given
  mass 55.93. New outputs `mass_Da`, `monoisotopic_offset`, `most_abundant_offset` (known answer 5).
- **NIST masses for Fe, Zn and Se.** 0.1.2 had older values, up to $1.2 \times 10^{-6}$ u off
  ($^{56}$Fe 55.9349375 against 55.93493633). Average masses of Se (78.96 → 78.971) and F
  (18.9984032 → 18.998403163) as on the NIST page.
- **Intensities relative to the whole envelope.** 0.1.2 scaled to the largest peak among those
  listed, so $\mathrm{C_{200}}$ with max_isotopes 1 gave M+1 = 100 % when M+2 is larger (known
  answer 8).
- **RDBE counts B, Na and K.** 0.1.2 left them out: sodium acetate had RDBE 1.5, now 1 (known
  answer 7).
- **Nominal mass.** `nitrogen_rule_even_nominal` is now the parity of the nominal mass itself.
  0.1.2 gave the parity of the N count, which differs for radicals (CH3: nominal 15, odd).
- **Target-mass search is complete.** 0.1.2 stopped at 40 C, 12 O, 8 N, tried one H count per
  (C, N, O), and reported `candidate_count` after cutting the list to 20. $\mathrm{C_4H_3N_9}$ and
  $\mathrm{C_{44}H_{90}}$ were not found; 400 Da at 20 ppm gave 12 of 22 (known answers 9-11). New
  output `candidates_listed`.
- **Refused, where 0.1.2 gave a number:** a formula with a 0 count (C0H4 was read as H4), brackets,
  spaces (0.1.2 skipped them, so "C6 H6" was read as C6H6) or a count above 1,000,000; formula and target_mass together (0.1.2 ignored the target);
  target_mass above 1500 Da; tol_ppm outside 0 to 1000; max_isotopes outside 0 to 200; an envelope
  wider than 40,000 nominal masses.

## What a second witness should check

1. **A measured spectrum.** Every known answer is computed from the NIST abundances. Natural
   abundances vary (the NIST values are representative, with ranges), so a measured M+1 can
   differ by a few percent of its size. No case compares with a measured envelope.
2. **The abundance table.** `check/nist_isotopes.json` was transcribed by script from the
   downloaded NIST page; the program's table was generated from the same transcription. A
   witness should diff both against the page and check that every element's abundances sum to 1.
3. **Peaks are nominal.** Isotopologues with the same nominal offset are one peak (at M+2,
   $^{37}$Cl and $^{13}$C$_2$ are merged, their masses averaged). At high resolution they are
   separate peaks; `mass_Da` is their weighted mean, not either one.
4. **Very large formulas.** Probabilities below about $10^{-308}$ are reported as 0 (C100000's
   monoisotopic peak, about $10^{-467}$). The truncation rule (stop where the probability left
   out is less than the largest peak found) was checked only up to C1000000H1000000.
5. **Target mode chemistry.** Only CHNO, $c \ge 1$, integer RDBE ≥ 0. It does not apply
   Senior's rules, element ratio limits or isotope fit, so for a mass above 300 Da at 5 ppm it
   lists many formulas no chemist would consider.

## Known answers (11 cases)

Cases 3-11 and the new values of cases 1-2 were fixed before the 0.2.0 code ran, by
`check/expected.py` (exact rational arithmetic for the envelopes, a brute-force search over all
four counts for target mode). On the 0.1.2 binary cases 1 and 2 pass and cases 3-11 fail. In
case 11 the expected ppm error was first written without its sign (the script printed $|ppm|$);
it was corrected to −0.11755 after the 0.1.2 run showed the sign, and checked by hand: the formula's
mass, 399.99995297963 Da, is below 400.

1. Aspirin: 180.042259 Da, RDBE 6, M+1 $= 9.9785363\,\%$. 0.1.2's case expected 9.88 ± 0.1,
   which had no source and was 0.1 too low; tightened to the closed form.
2. Chlorobenzene: M+2 $= 32.174991\,\%$ (0.1.2's case: 32.19 ± 0.15, tightened).
3. HCl: M+2 $= 0.2424/0.7576$, mass 37.97372763423.
4. $\mathrm{Br_2}$: the top is M+2; M $= a/(2b) = 51.399\,\%$.
5. Fe: offset 0 is $^{54}$Fe at 53.93960899; the monoisotopic 55.93493633 is offset 2.
6. Se: average 78.971; monoisotopic 79.9165218; offset 0 is $^{74}$Se.
7. Sodium acetate: RDBE 1, nominal mass 82.
8. $\mathrm{C_{200}}$ with max_isotopes 1: M $= 42.957\,\%$ of the M+2 top.
9. 177.05114113656 Da at 0.5 ppm: only $\mathrm{C_4H_3N_9}$.
10. 618.7042529007 Da at 0.2 ppm: only $\mathrm{C_{44}H_{90}}$.
11. 400 Da at 20 ppm: 22 formulas, 20 listed, the closest $\mathrm{C_9H_4N_8O_{11}}$.

## Sources

- NIST, "Atomic Weights and Isotopic Compositions for All Elements",
  https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all
  (downloaded 11 December 2026): isotope masses, representative compositions, the selenium
  standard atomic weight and the interval standard atomic weights.
- No code was read from any other implementation.
