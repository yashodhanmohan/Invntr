# `molecule`: formula, masses and drug-likeness numbers from SMILES

One molecule per line, an optional name after a space. For each it gives:

- the formula;
- the average and monoisotopic masses;
- Wildman-Crippen $\log P$ and Ertl TPSA;
- Lipinski donors and acceptors, rotatable bonds, heavy atoms and rule-of-five violations.

Files: `molecules.csv` and `library.sdf`.

The chemistry is the `bench-chem` crate (`packs/chem/crates/chem`), shared with `potion`.

## What each reading is

| Reading | Operation | Source of the numbers |
|---|---|---|
| `formula` | Hill order, charge as a suffix | convention |
| `mw` | sum of standard atomic weights | CIAAW 2024 abridged weights (84 of 84 equal, checked by script) |
| `exact_mass` | most abundant isotope of each element, minus $m_e$ per + charge | the crate's own table of 60 isotope masses; equal to NIST to $5 \times 10^{-9}$ u for 58 of them (Be and B are rounded to 6 decimals) |
| `logp` | sum of atom contributions, first matching SMARTS type wins | `crippen.txt` (RDKit's transcription of Wildman & Crippen 1999) |
| `tpsa` | sum of N and O contributions | the program's table of Ertl's types |
| `hbd`, `hba`, `lipinski_violations` | H on N and O; N and O atoms; MW > 500, logP > 5, HBD > 5, HBA > 10 | Lipinski's rule of five as counted here |
| `rotatable_bonds`, `heavy_atoms` | counts | definitions in `descriptors.rs` |
| `library.sdf` | 2D layout | drawn output: not checked by a known answer |

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Isotope labels are refused.** 0.1.2 ignored them and returned the unlabelled masses as if
  they were right: `[13CH4]` gave 16.031300 Da (the true value is 17.034655), and `[2H]O[2H]`
  gave the mass of ordinary water. The crate has no table of isotope masses, so 0.2.0 refuses the
  line with that reason. A full NIST isotope table was tried and withdrawn: NIST holds copyright
  in that compilation (see "Not done").
- **An over-valent B, C, N, O or F atom is refused.** 0.1.2 accepted `C(C)(C)(C)(C)C`, a neutral
  carbon with five bonds, and reported the formula C6H15. Heavier atoms may hold more bonds than
  their normal valence (ClO4-, ClF3, SF6, BrF5), so they are not refused. These still give the
  same formula and masses as in 0.1.2.
- **TPSA is null, with a warning, when an N or O atom is of a type outside the table.** 0.1.2 used
  a rule of the code ($30.5 - 8.2\,\text{degree} + 1.5\,\text{H}$ for N, $28.5 - 8.6\,\text{degree}
  + 1.5\,\text{H}$ for O) that is not part of the published table. Water (31.5), ammonia (35.0)
  and NH4+ (36.5) got their TPSA that way.
- **Zirconium's weight is 91.222** (CIAAW 2024); it was 91.224.
- **Warnings** say why `exact_mass` is null (for example Tc, Ce, U) and when `mw` uses a mass
  number because CIAAW gives no standard weight (Tc, Pm, Po onwards except Th, Pa, U).
- **New readings:** `hbd`, `hba`, `rotatable_bonds`, `heavy_atoms`, `warnings`. Before, they were
  in the CSV only or nowhere. The manifest now declares `logp`, `tpsa`, `lipinski_violations` and
  `name`. The CSV quotes a name that holds a comma or a quote.

Old against new over 50 molecules (acids, bases, salts, ions, rings, aromatics, metals, labels, a
C40 chain): only the changes above. Every other reading, every exact mass included, was
identical.

## What a second witness should check

The known answers check masses by hand, two Crippen sums by hand, TPSA against PubChem for two
molecules, and the Lipinski count. They cannot see these:

1. **The Crippen typing of anything bigger than ethanol.** Each atom takes the first SMARTS in
   `crippen.txt` that matches it. A wrong match order, or a SMARTS feature the matcher reads
   differently, changes $\log P$ without any error. A witness should take molecules whose
   Wildman-Crippen $\log P$ is published with their atom types, and compare atom by atom.
2. **The TPSA table itself.** The program's 26 N and 6 O contributions were not checked against
   Ertl's paper (J. Med. Chem. 43 (2000) 3714, Table 1) in this round. PubChem gives caffeine
   58.4 Å² where this instrument gives 61.82: three aromatic N at 4.93, one at 12.89, two C=O at
   17.07. The cause is not established; it may be a different method on PubChem's side, or a
   type error here.
3. **Aromaticity.** TPSA, $\log P$ and ring counts depend on which atoms are read as aromatic.
   Kekulé and aromatic SMILES of one molecule should give the same numbers. The `bench-chem`
   unit tests check this for caffeine's formula only, not its TPSA or $\log P$.
4. **Valence edge cases.**
   - A neutral N with five single bonds (`CN(C)(C)(C)C`) is still accepted, because valence 5 is
     allowed for nitro written as `N(=O)=O`.
   - Hypervalent S, P and halogens are accepted with whatever hydrogens the valence rules give.
   - The refusals are checked by hand only, because a known answer cannot expect a refusal.
5. **The exact-mass table.** 60 elements have an isotope mass in the crate; 22 elements with
   stable isotopes (Ce to Lu, Hf, Ta, Re, Os, Ir, Tl, Th, Pa, U) do not, so their compounds get
   a null exact mass. Where the table's values come from is not recorded; they were compared with
   NIST here (equal to $5 \times 10^{-9}$ u, Be and B to $10^{-6}$).
6. **The SDF file.** Its 2D coordinates are drawn output, and no known answer checks them. A
   witness could check that each record's atom and bond counts and its formula match the reading.
7. **Donor count convention.** `hbd` counts hydrogens on N and O (water 2), as Lipinski counted
   "OHs and NHs". PubChem counts donor atoms (water 1).

## Known answers (5 cases)

Cases 3 to 5 were fixed before the new code ran, by hand, in exact fractions by
`check/expected.py` (run it with `python3`).
- Cases 3 and 4 fail on 0.1.2 only because `hbd` and `hba` were not readings.
- Case 5 also fails on 0.1.2 on water's TPSA (31.5).

1. Aspirin: C9H8O4, 180.159 g/mol, 180.042259 Da (from 0.1.2). It now also checks TPSA 63.6
   (PubChem CID 2244); that expectation was added after the instrument had printed 63.6.
2. Caffeine: C8H10N4O2, 194.194 g/mol, 194.080376 Da (from 0.1.2).
3. Ethanol:
   - $2(12.011) + 6(1.0080) + 15.999 = 46.069$ g/mol;
   - $24 + 6(1.00782503223) + 15.99491461957 = 46.04186481295$ Da;
   - $\log P = 0.1441 - 0.2035 - 0.2893 + 5(0.123) - 0.2677 = -0.0014$ (types C1, C3, O2, H1,
     H2, as the hand typing reads `crippen.txt`);
   - TPSA 20.2 ± 0.05 (PubChem CID 702; the program's table gives 20.23);
   - 1 donor, 1 acceptor.
4. C40H82: $563.096 > 500$ g/mol and $\log P = 40(0.1441) + 82(0.123) = 15.85 > 5$, so 2
   violations; 0 donors, 0 acceptors, TPSA 0.
5. Three lines in one run:
   - NH4+: $14.00307400443 + 4(1.00782503223) - 0.000548579909 = 18.033825553441$ Da, 4 donors;
   - NaCl: 58.44 g/mol and 57.958621964 Da;
   - water: 18.015 g/mol, 2 donors, TPSA null.

## Not done

- **Masses of isotope-labelled molecules.** They need a table of isotope masses. The NIST table
  ("Atomic Weights and Isotopic Compositions", Standard Reference Database 144) was transcribed
  and worked: all labelled known answers passed on both machines. It was withdrawn before
  release because NIST secures copyright in its Standard Reference Data compilations ("All rights
  reserved"), which is not clearly compatible with MIT OR Apache-2.0. The owner can decide.

## Sources

- CIAAW, Abridged Standard Atomic Weights 2024, https://www.ciaaw.org/abridged-atomic-weights.htm
  (read 11 December 2026). The program's 84 weights were compared with it by script; Zr was the
  one difference and was corrected.
- NIST, Atomic Weights and Isotopic Compositions for All Elements,
  https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all
  (downloaded 11 December 2026). It was used to check the crate's 60 values and for the
  individual masses in the hand calculations; none was copied into the program.
- Electron mass 0.000548579909 u (CODATA; recalled, as already in the program).
- Wildman & Crippen, J. Chem. Inf. Comput. Sci. 39 (1999) 868: the parameter table as RDKit
  transcribed it (`crippen.txt`, BSD-3-Clause, see `ATTRIBUTION.md`). The paper was not opened.
- PubChem PUG REST, CIDs 702, 962, 2244 and 2519 (TPSA, formula, masses), read 11 December 2026.
- No code was read from RDKit, Open Babel or CDK in this round.
