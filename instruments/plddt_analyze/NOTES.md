# `plddt_analyze`: AlphaFold confidence summary

AlphaFold writes its per-residue confidence, pLDDT (0 to 100), into the B-factor column of its PDB
and mmCIF files (EMBL-EBI AlphaFold course, "AlphaFold inputs and outputs recap"). This instrument
reads the B-factor of each CA atom of one model and gives:
- the mean, median, minimum and maximum;
- the shares in the four AlphaFold DB bands;
- the runs of consecutive residues below 50 (`disordered_regions`) and at or above 70
  (`confident_domains`).

## The band edges

The AlphaFold DB legend, as printed on the EMBL-EBI course page "pLDDT: understanding local
confidence", writes every band with strict signs:
- Very high (pLDDT > 90)
- Confident (90 > pLDDT > 70)
- Low (70 > pLDDT > 50)
- Very low (pLDDT < 50)

So the values 90, 70 and 50 fall in no band. This instrument puts each edge in the band above it:
90 is very high, 70 confident, 50 low. That is its own convention (known answer 3).

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Runs stop at a chain change and at a gap in the numbering.** 0.1.2 joined runs across chains
  and across missing residues, in file order: two chains' disordered ends counted as one region,
  and residues 1, 2, 5, 6 as one region "1 to 6". A run continues from residue $n$ to $n+1$, or to
  the same number with another insertion code (52, 52A, 53 is one run). Each region now names its
  chain; `start_icode` and `end_icode` carry insertion codes.
- **Refused, where 0.1.2 gave a number:**
  - a CA with no B-factor (0.1.2 read it as 0, "disordered");
  - a value outside 0 to 100 (0.1.2 accepted 150);
  - a `chain` with no CA atoms.
- **`input_scale`** says whether the values were read as fractions ("fraction": every value
  between 0 and 1, and the largest above 0, so multiplied by 100) or as percentages. 0.1.2 did this
  silently.
- The file is read strictly (see `pdb_parse` NOTES). Several models are refused.
- `low_pct`, `min_plddt`, `max_plddt` and the two region lists are now declared outputs (they
  were printed before).

## What a second witness should check

1. **That the input really is a pLDDT.** A crystal structure's B-factors between 0 and 100 pass
   every check and give meaningless "confidence". Nothing in the file says which it is. A witness
   should confirm that the source is a predicted model.
2. **The fraction rule.** A model whose every pLDDT is at most 1 on the 0-100 scale is read as
   fractions and multiplied by 100. Such a model is implausible, but not impossible for a very
   short, very poor model.
3. **A real AlphaFold DB entry.** Compare the mean pLDDT and band shares with the values the
   AlphaFold DB page shows for the same entry. No such published value is a known answer yet.
4. **The edge convention.** Another tool may put 90 in "confident". The shares then differ for
   values sitting exactly on an edge, which AlphaFold's two-decimal output makes possible.
5. **Only CA atoms are read.** Residues without a CA (a broken file) do not appear. Glycine and
   other residues count equally.

## Cross-check on real files (reported, not known answers)

- **AlphaFold model AF-P69905-F1 (v6, haemoglobin alpha):** mean pLDDT 98.0637 over 142 residues.
  The AlphaFold DB API (`/api/prediction/P69905`, read 11 December 2026) gives 98.06 as the
  model's global metric value. That agrees to its two decimals. It was not set as a known answer,
  because the model file is 92 kB, and because the value was seen after the program had already
  read the file once.
- **Crambin, PDB 1CRN (a crystal structure):** accepted, mean "pLDDT" 5.81, "disordered" across all
  46 residues. That is check 1 above in practice: crystal B-factors pass every test and mean
  nothing as confidence.

## Known answers (6 cases)

All were fixed before the new code ran, by hand arithmetic. Cases 4 and 5 failed on the 0.1.2
binary with one region instead of two. Cases 1 and 2 failed there only on the new `input_scale`
reading; cases 3 and 6 pass on it.

1. Values 95, 92, 78, 42, 35, 85:
   - mean 71.1667, median $(78 + 85)/2 = 81.5$;
   - 1/3 very high, 1/3 confident, 1/3 disordered in one region (kept from 0.1.2, two checks
     added).
2. The same values as fractions: the same results, `input_scale` "fraction".
3. 90, 70, 50, 49.99: one value in each band.
4. Chain A ends below 50 and chain B starts below 50: two regions.
5. Residues 1, 2, 5, 6 below 50: two regions, 1-2 and 5-6.
6. Residues 52, 52A, 53 below 50: one region of 3.

## Sources

- EMBL-EBI training course "AlphaFold: a practical guide", pages "pLDDT: understanding local
  confidence" (band legend, 0-100 scale) and "AlphaFold inputs and outputs recap" (pLDDT stored in
  the B-factor field). Both read 11 December 2026.
- Jumper et al., Nature 596 (2021) 583, cited by that course for AlphaFold2 (not opened).
- No code was read from any other implementation.
