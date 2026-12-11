# `smiles_graph`: molecular graph readings from a SMILES string

It reads a SMILES string into a graph. From the graph it reports the Hill formula with net charge;
the monoisotopic mass of the neutral atoms; the average MW; RDBE; the ring count (cyclomatic
number); HBD and HBA as N/O atom counts; rotatable bonds; Ertl TPSA; and the rule-of-five criteria
it can count.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

Issue #6 and the audit behind it found the following problems in 0.1.2.

- **Hydrogens on aromatic atoms.**
  - 0.1.2 gave aromatic sulfur a hydrogen. Thiophene came out $\mathrm{C_4H_5S}$ and
    2-methylthiophene $\mathrm{C_5H_7S}$, with wrong masses (85.011 Da for thiophene, against
    84.003).
  - 0.2.0 follows OpenSMILES v1.0: an aromatic atom stands for its Kekulé form. Each aromatic bond
    counts 1; an aromatic atom whose normal valence still has room takes one double bond in the
    ring; the rest of the room is hydrogens.
  - The instrument then checks that the double bonds can actually be placed (a perfect matching),
    and refuses when they cannot. For example, pyrrole written `c1ccnc1` must be `[nH]1cccc1`.
- **Bracket atoms.**
  - 0.1.2 read `[se]` as aromatic S, so selenophene came out $\mathrm{C_4H_4S}$.
  - It silently dropped isotope labels and anything else it did not read: a `[13CH4]` mass was the
    $^{12}$C mass.
  - 0.2.0 reads se, as and te. It refuses isotopes and the wildcard, and any bracket text other
    than element, @/@@, H count, charge and atom class.
- **Biphenyl-type bonds.** A bond written without a symbol between two aromatic rings is single
  (OpenSMILES). 0.1.2 kept it aromatic, so it was not counted as rotatable.
- **TPSA.**
  - 0.1.2 gave every aromatic N without H 12.89 Å². The right values are 4.93 for N-methylpyrrole
    and 4.41 for indolizine. It gave nitro N 12.36 (right: 11.68), and charged N an uncharged type
    (`[NH4+]` 26.02).
  - 0.2.0 implements the Ertl types listed below and returns `tpsa_A2: null`, with a warning, for
    any N or O it has no type for. That includes every charged N, and charged O other than O⁻.
  - Write nitro as `N(=O)=O` to get its TPSA.
  - `veber_pass` is null when TPSA is null.
- **Formula and charge.** The formula now carries the net charge as PubChem writes it (`H4N+`),
  and the new reading `ion_charge` gives it as a number. `exact_mass_Da` stays the monoisotopic mass
  of the neutral atoms, PubChem's convention (`[NH4+]` 18.034374 Da). For the mass of the ion,
  subtract $z\,m_e$.
- **Rule of five.**
  - 0.1.2 had no logP and still reported `lipinski_pass`.
  - 0.2.0 takes an optional `logp`, which you supply from a method you trust. It reports
    `lipinski_violations` (criteria out of range: MW > 500, HBD > 5, HBA > 10, and logP > 5 when
    given) and `lipinski_logp_checked`, and warns when logP is missing.
  - `lipinski_pass` keeps its 0.1.2 meaning, "no criterion out of range among those checked", so
    published replays agree.
  - How many violations make the alert is not settled here. Secondary sources disagree ("more
    than one", "two or more", "more than two"), and I could not open the 1997 paper's text. So
    no alert count is encoded. Use `lipinski_violations` with the rule you cite.

Outputs changed meaning for aromatic S, Se, charged and isotope inputs, so this is a minor bump:
0.1.2 → 0.2.0. For molecules without those features, the readings of 0.1.2 are unchanged. The
`nature-660-rotor` paper recipe (smiles_graph 0.1.2, 14 readings) replays with 0.2.0 and agrees on
all 14, and on all 53 steps of the recipe.

`fingerprint_sim` shares this parser. Its fingerprints change for molecules with aromatic S or Se,
and it now refuses the inputs this instrument refuses. Its known answers still pass.

## Known answers (11 cases)

They were registered before the new code ran. On the 0.1.2 binary, cases 2 and 6–11 failed:
thiophene $\mathrm{C_4H_5S}$, `H4N`, selenophene $\mathrm{C_4H_4S}$, $\mathrm{C_5H_7S}$, and TPSA
12.89, 12.89 and 46.5. Cases 1 and 3–5 pass on both versions.

Formulas and masses are from PubChem (the PUG REST properties `MolecularFormula` and
`MonoisotopicMass`, read 11 December 2026).

1. Aspirin. Kept from 0.1.2.
2. Thiophene, CID 8030: $\mathrm{C_4H_4S}$, 84.0033713 Da; HBA 0, TPSA 0.
3. Furan, CID 8029: $\mathrm{C_4H_4O}$, 68.026214747 Da; TPSA 13.14.
4. Pyrrole, CID 8027: $\mathrm{C_4H_5N}$, 67.042199164 Da; HBD 1, TPSA 15.79.
5. Pyridine, CID 1049: $\mathrm{C_5H_5N}$, 79.042199164 Da; TPSA 12.89.
6. Ammonium, CID 223: `H4N+`, 18.034374132 Da (neutral-atom sum); charge 1; TPSA null.
7. Selenophene, CID 136130: $\mathrm{C_4H_4Se}$, 131.94782 Da (PubChem gives 5 decimals; tolerance
   $10^{-4}$).
8. 2-Methylthiophene, CID 11126: $\mathrm{C_5H_6S}$, 98.01902136 Da.
9. 1-Methylpyrrole, CID 7304: $\mathrm{C_5H_7N}$, 81.057849228 Da; TPSA 4.93.
10. Indolizine, CID 9230: $\mathrm{C_8H_7N}$, 117.057849228 Da; TPSA 4.41.
11. Nitromethane, CID 6375: $\mathrm{CH_3NO_2}$, 61.016378338 Da; TPSA 45.82.

Unit tests in `packs/science/src/smiles.rs` cover:

- Formulas: benzothiophene, indole, 2-pyridone, pyridinium, biphenyl.
- Refusals: `c1ccnc1`, isotopes, `@TH1`, wildcards, an aromatic atom outside a ring, an
  odd-membered all-carbon aromatic ring.
- Biphenyl's rotatable bond.
- Acetate TPSA 40.13 (PubChem 40.1).
- The charged-N TPSA refusal.

## TPSA types and where each value was checked

Contributions are from P. Ertl, B. Rohde and P. Selzer, J. Med. Chem. 43 (2000) 3714–3717,
Table 1. **I did not open the paper.** Each value was recalled, then checked against PubChem's TPSA
(Cactvs, which implements Ertl's method) for a molecule containing that one polar type. PubChem
rounds to 0.1 Å², and every value below agrees within that rounding.

| Type | Value | PubChem check |
|---|---|---|
| ether O | 9.23 | dimethyl ether 9.2 |
| O in a 3-ring | 12.53 | oxirane 12.5 |
| =O | 17.07 | acetone 17.1 |
| OH | 20.23 | methanol 20.2 |
| O⁻ | 23.06 | acetate 40.1 − 17.07 |
| aromatic o | 13.14 | furan 13.1 |
| tertiary N | 3.24 | trimethylamine 3.2 |
| N in a 3-ring, tertiary | 3.01 | 1-methylaziridine 3.0 |
| NH in a 3-ring | 21.94 | aziridine 21.9 |
| NH | 12.03 | dimethylamine 12.0 |
| NH₂ | 26.02 | methylamine 26.0 |
| =N− | 12.36 | N-methylmethanimine 12.4 |
| =NH | 23.85 | methanimine 23.9 |
| ≡N | 23.79 | acetonitrile 23.8 |
| N(=O)=O (pentavalent) | 11.68 | nitromethane 45.8 − 2 × 17.07 |
| aromatic n | 12.89 | pyridine 12.9 |
| aromatic [nH] | 15.79 | pyrrole 15.8 |
| aromatic n, three aromatic bonds | 4.41 | indolizine 4.4 |
| aromatic n with an exocyclic single bond | 4.93 | 1-methylpyrrole 4.9 |
| aromatic n with an exocyclic =O | 8.39 | pyridine N-oxide 25.5 − 17.07 |
| =N= in an azide | 13.60 | not checked |

The azide value (13.60) is the only one not checked. As in Ertl's standard TPSA, S and P are not
counted, so thiophene has TPSA 0 (PubChem's 28.2 includes S).

## Sources

- OpenSMILES specification v1.0 (C. A. James, 2016-05-15, GFDL-1.2), sections "Organic Subset" and
  "Kekule and Aromatic Representations". Read; the rules were implemented fresh. No text or code
  was copied.
- PubChem PUG REST: formulas, monoisotopic masses and TPSA of the compounds named above.
- C. A. Lipinski, F. Lombardo, B. W. Dominy and P. J. Feeney, Adv. Drug Deliv. Rev. 23 (1997)
  3–25. The PubMed abstract of the 2001 reprint (Adv. Drug Deliv. Rev. 46 (2001) 3–26,
  PMID 11259830) was read for the thresholds: HBD > 5, HBA > 10, MW > 500, CLogP > 5 or
  MLogP > 4.15. The donor and acceptor counts follow the paper's N/O convention as commonly quoted;
  I did not see it in the abstract.
- Ertl et al. 2000, as above.
- No code was read from RDKit, Open Babel, CDK or any other implementation.

## What it does not cover

- **No logP and no stereochemistry.** Stereo marks are read but carry no meaning.
- **No isotopes.** They are refused.
- **No aromaticity perception.** Aromatic atoms must be written in lower case, or the molecule in
  Kekulé form.
- **No charge-separated TPSA types.**
- **HBD counts N/O atoms carrying H, not hydrogens.** NH₂ counts as 1.
