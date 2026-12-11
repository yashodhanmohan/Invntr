# `protein_props`: ProtParam-style properties of a protein

From a protein sequence (the 20 standard one-letter codes; one final `*` allowed) the instrument
computes:

- **Average mass:** the sum of ExPASy's average residue masses plus one water (18.01524 Da), as
  ExPASy's Compute pI/Mw does.
- **Isoelectric point and net charge** at a pH from 0 to 14:
  - Henderson-Hasselbalch fractions for the N-terminus, the C-terminus and the side chains
    K, R, H, D, E, C, Y;
  - pK values attributed to Bjellqvist et al. (1993, 1994);
  - the pI is the pH of zero charge, found by bisection between 0 and 14.
- **Extinction coefficients at 280 nm** (L mol⁻¹ cm⁻¹): $5500\,n_W + 1490\,n_Y$, plus 125 per
  cystine (every Cys pair) for the oxidised value. These are the values ProtParam's documentation
  gives (Pace et al. 1995).
- **GRAVY:** the mean Kyte-Doolittle hydropathy.
- **Aromaticity:** $(n_F + n_W + n_Y)/\text{length}$.

## What is not checked: the pK set

ExPASy's documentation names the Bjellqvist papers but does not print their pK values, and the
papers were not opened for this version. So the pK table in the program (N-terminus 7.5, with
per-residue values for A, M, S, P, T, V, E; C-terminus 3.55, or 4.55 when the last residue is D and 4.75 when it is E;
K 10.0, R 12.0, H 5.98, D 4.05, E 4.45, C 9.0, Y 10.0) is **not verified**. The pI known answer
(case 3) checks the arithmetic with these values, not the values themselves.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **No pI outside pH 0 to 14.** 0.1.2 returned the bisection's end point, 14.0, for 150 Arg, whose
  charge stays positive at pH 14. 0.2.0 gives null and a warning (known answer 6).
- **Water mass from the cited table.** 18.01524 Da (ExPASy) instead of 18.01528; every mass is
  0.00004 Da lower.
- **Refused, where 0.1.2 gave a number:**
  - a stop inside the sequence (0.1.2 dropped every `*`, so MK\*AA was read as MKAA);
  - a pH outside 0 to 14 (0.1.2 accepted pH 20).
- **Units:** the extinction coefficients are now declared in L/(mol cm). 0.1.2 declared them
  dimensionless.
- **New outputs declared:** `ph`, `positive_residues`, `negative_residues`, `warnings`.

## What a second witness should check

1. **The pK set against the Bjellqvist papers.** This is the one table in the instrument that
   nobody has checked against a source.
2. **ExPASy's own output.** Run a few UniProt sequences through ExPASy ProtParam and compare mass,
   pI, extinction and GRAVY. The insulin B chain case (case 1) has loose tolerances (±1 Da,
   ±0.15 pH) and no stated source for its numbers.
3. **Selenocysteine (U), pyrrolysine (O) and ambiguity codes (B, Z, X).** Refused here. ExPASy
   gives them masses.
4. **What the pI is.** It is a calculation from free-residue pK values, not a measurement.
   Bjellqvist's values were fitted to denaturing gels (urea), so they suit 2-D gel work, not
   native proteins.
5. **"Oxidised" means every pair of Cys forms a cystine.** That is the convention, not a fact
   about any real protein.

## Known answers (6 cases)

All were fixed before the new code ran, in closed form. On the 0.1.2 binary:
- cases 2 and 5 failed on the water mass (132.11908 against 132.11904);
- case 6 returned pI 14.0.

1. Human insulin B chain: mass 3429.94 ± 1, extinction 2980/3105, pI 6.9 ± 0.15 (kept from
   0.1.2; the source of these numbers is not recorded).
2. GG: $2 \times 57.0519 + 18.01524 = 132.11904$ Da.
3. G alone: only the termini ionise, so pI $= (7.50 + 3.55)/2 = 5.525$; the charge at pH 7.4 is
   $1/(1+10^{7.4-7.50}) - 1/(1+10^{3.55-7.4})$.
4. WYCCAILV:
   - extinction $5500 + 1490 = 6990$, and 7115 with one cystine;
   - GRAVY $17.1/8 = 2.1375$;
   - aromaticity $2/8$.
5. GG\*: as GG.
6. 150 Arg: the charge at pH 14 is $150/101 + \ldots - 1 = 0.485 > 0$, so there is no pI.

## Sources

- ExPASy, average residue and water masses: https://web.expasy.org/findmod/findmod_masses.html.
- ExPASy Compute pI/Mw documentation: https://web.expasy.org/compute_pi/pi_tool-doc.html. It names
  Bjellqvist et al., Electrophoresis 14 (1993) 1023 and 15 (1994) 529, but does not give their
  values.
- ProtParam documentation: https://web.expasy.org/protparam/protparam-doc.html (extinction values;
  it cites Pace et al., Protein Sci. (1995) 2411-2423, and Kyte & Doolittle for GRAVY).
- Kyte-Doolittle values: https://web.expasy.org/protscale/pscale/Hphob.Doolittle.html (Kyte &
  Doolittle, J. Mol. Biol. 157 (1982) 105). Every value matches the program.
- All four pages read 11 December 2026.
- No code was read from Biopython or any other implementation.
