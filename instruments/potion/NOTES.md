# `potion`: PotionCraft's chemistry engine, run as a batch

`potion` runs a list of engine commands on one document and returns one result per step. The
engine has 71 commands (`commands=""` lists them). They fall into the families below. Known answers
check four of them. The rest are reachable but not checked by a known answer, and this file says
so for each.

The chemistry is the `bench-chem` crate (`packs/chem/crates/chem`), shared with `molecule`. NMR is
`bench-nmr` (`packs/chem/crates/nmr`).

## The command families and what checks them

| Family | Commands | Checked by |
|---|---|---|
| Formula and masses | `draw.smiles`, `mol.info` | known answers 1 and 2 |
| Drug-likeness | `mol.properties` | known answer 2 (TPSA, donors), and `molecule`'s cases (same code) |
| Reaction table | `draw.reactionSmiles`, `reaction.setAmount`, `reaction.table`, `reaction.clearAmounts` | known answers 1, 3, 4 |
| Atom balance | `reaction.info` | known answer 3 |
| 1D NMR | `nmr.sample`, `nmr.autoIntegrate`, `nmr.reference`, `nmr.info` | known answer 5 (synthetic spectrum only) |
| NMR from files | `nmr.open`, `nmr.set`, `nmr.autoPhase`, `nmr.referenceSolvent`, `nmr.addIntegral`, `nmr.normalize`, `nmr.assign`, `nmr.export*` | not checked by a known answer |
| Export | `file.exportMol`, `file.exportSdf`, `file.exportSvg`, `file.exportRxn`, `file.exportTable`, `mol.molfile`, `mol.svg`, `mol.smiles` | not checked by a known answer: files and drawn output |
| Drawing and editing | `draw.*`, `atom.*`, `bond.*`, `edit.*`, `template.add`, `group.*`, `scheme.*` | not checked by a known answer |
| Files and lists | `file.open`, `file.save*`, `file.import*`, `file.openList`, `list.*` | not checked by a known answer |

## Version 0.2.1 (11 December 2026, issue #5): one FFT code path

The NMR processing used rustfft's planner, which picks AVX, SSE or NEON code by what the processor
has, and each sums in its own order. It now uses rustfft's plain (scalar) planner on every machine.
Measured on the five known answers: the same readings and files as 0.2.0, on a Mac (arm64) and on
a Linux machine (x86-64), and between the two.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **The summary no longer claims PNG export.** No command in the batch writes a PNG. The
  PotionCraft MCP server could render one; this instrument cannot.
- **Isotope labels no longer give a silent wrong mass.**
  - The crate has no table of isotope masses. 0.1.2 gave `[13CH4]` the exact mass of ordinary
    methane (16.0313 Da; the true value is 17.0347).
  - Now `mol.info` gives a null exact mass for a labelled structure and a warning per labelled
    atom.
  - The average weight, here and in the reaction table, still counts a labelled atom at its
    element's standard weight (16.043 for `[13CH4]`), and the warning says so.
- **Zirconium's weight is 91.222** (CIAAW 2024), as in `molecule`.
- **`mol.properties` gains `tpsaEstimatedAtoms`.** This counts the N and O atoms outside Ertl's
  table, whose share of `tpsa` is the code's own estimate (water, ammonia, NH4+). `tpsa` keeps
  its number here (in `molecule` it becomes null).
- **The summary states the rounding:** reaction table amounts are printed to 4 significant figures,
  the yield to 0.1 %.

Old against new, over 20 batches:
- formula and masses for 13 structures, with every export command;
- the aspirin and ester tables, with RXN and CSV export;
- the NMR sample, with peak and JCAMP export;
- the known answers.

The only differences were the labelled exact masses (now null, with the warning), Zr and the new
`tpsaEstimatedAtoms` key. Every exported file (MOL, SVG, RXN, CSV, JCAMP, peak list) was
byte-identical.

## What a second witness should check

1. **NMR on a real spectrum.** Known answer 5 processes a spectrum that the same engine
   synthesizes. An error shared by the synthesizer and the processor would cancel, for example
   the sign of the ppm axis or the carrier offset. A witness should open a published JCAMP-DX
   spectrum with assigned shifts and couplings (`nmr.open` on a staged file) and compare peaks,
   integrals and J.
2. **Phase and baseline.** The synthetic FID has no phase error to correct. `nmr.autoPhase`,
   `nmr.set` (p0, p1, line broadening) and the baseline step are run but not judged. A spectrum
   with a known phase error would test them.
3. **Exported files.** MOL, SD, RXN, SVG, JCAMP and CSV are byte-identical between versions, but
   no known answer checks that they are right. A witness should read each file back into another
   program and compare atoms, bonds, charges, isotopes and stereo.
4. **Coefficients from the drawing.** The reaction table takes coefficients only from
   `reaction.setAmount`. Known answer 3 balances 2 H2 + O2 that way. A reaction drawn with
   repeated molecules (`[H][H].[H][H].O=O>>O.O`) balances in `reaction.info` (checked by hand),
   but how its table rows, equivalents and limiting reagent come out was not tested.
5. **Rounding of tiny and huge amounts.** Amounts are printed to 4 significant figures. At
   $10^{-300}$ mg the printed number shows rounding noise (8.187999999999995e-303). The range
   where 4 figures hold was not tested.
6. **Labelled structures in the reaction table.** A labelled reactant or product is weighed as its
   element, so its mmol and theoretical mass are off by the label's mass difference. Only
   `mol.info` warns about it.
7. **Editing commands.** Undo, redo, atom and bond edits, templates and groups change the structure
   that every number above is computed from. None is checked here.

## Known answers (5 cases)

All values were fixed by hand before the run, from CIAAW 2024 weights and NIST isotope masses.
The arithmetic is written in each case name and in `check/expected.py` (run it with `python3`).

1. Aspirin from 1.000 g salicylic acid: 7.240 mmol; 1.000 g back is 76.7 % (from 0.1.2).
2. Ethanol and NH4+ in one drawing:
   - ethanol C2H6O, 46.069 g/mol, 46.041865 Da, TPSA 20.2 (PubChem CID 702), 1 donor;
   - NH4+ 18.039 g/mol and $14.00307400443 + 4(1.00782503223) - 0.000548579909 = 18.033826$ Da;
     its N is outside the TPSA table (`tpsaEstimatedAtoms` 1);
   - fails on 0.1.2 only because `tpsaEstimatedAtoms` is new.
3. $2\,\mathrm{H_2} + \mathrm{O_2} \to 2\,\mathrm{H_2O}$, 10 and 6 mmol:
   - $\mathrm{H_2}$ limits ($10/2 < 6/1$);
   - water 10 mmol, 180.15 mg;
   - $\mathrm{O_2}$ 0.6 equiv;
   - unbalanced before the coefficients, balanced after.
4. Benzoic acid 500 mg, ethanol 3 equiv, $\mathrm{H_2SO_4}$ 0.1 mL of 18 M, ethyl benzoate 500 mg
   obtained:
   - 4.0942, 12.283 and 1.8 mmol;
   - 0.43964 equiv of acid;
   - 614.86 mg theoretical;
   - 81.3 % yield.
5. NMR: the synthetic spectrum's design (CH2 quartet 3.69 ppm, OH 2.61, CH3 triplet 1.22,
   $J = 7$ Hz, 2:1:3, 400.13 MHz) gives:
   - the outer quartet line at $3.69 + 1.5 \times 7/400.13 = 3.71624$ ppm;
   - integrals 2 : 1 : 3;
   - after referencing 1.22 to 1.25, every line moves by +0.03.

## Sources

- CIAAW Abridged Standard Atomic Weights 2024 and individual NIST isotope masses for the hand
  calculations, as in `molecule/NOTES.md` (both read 11 December 2026).
- The NMR design values are the parameters in `packs/chem/crates/nmr/src/synth.rs`; the line
  positions $\delta \pm kJ/\nu_0$ and the binomial multiplets are textbook first-order NMR.
- No code was read from another chemistry program in this round.
