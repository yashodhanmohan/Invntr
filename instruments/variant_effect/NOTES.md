# `variant_effect`: protein consequence of a coding DNA change

The instrument takes:
- a coding sequence that runs from ATG to its only in-frame stop codon;
- a 1-based position, the reference bases and the replacement bases.

It translates both sequences with the standard genetic code and compares the proteins. It
reports:
- the consequence;
- the HGVS protein description, when it can write it correctly;
- for one residue replaced by another, the BLOSUM62 score and Grantham's distance.

## The HGVS descriptions it writes

Following the HGVS Nomenclature protein pages (hgvs-nomenclature.org, read 11 December 2026):

| Change | Written as | Example |
|---|---|---|
| one residue replaced | substitution | `p.Val2Glu` |
| a new stop, also one reached by a frameshift | substitution to Ter | `p.Glu2Ter`, `p.Leu3Ter` |
| no protein change, one codon | `=` | `p.Val2=` |
| no protein change, more than one codon | `p.=` | |
| Met1 changed | unknown consequence | `p.Met1?` |
| frameshift | first changed residue, the new one, then the new stop counted from it as 1 | `p.Glu2AsnfsTer3`; `fsTer?` when no stop is reached |
| stop changed | extension, when the frame runs off the end of the sequence given | `p.Ter3GlnextTer?` |
| in-frame deletion, insertion, duplication | most C-terminal position (the 3' rule) | `p.Trp4del`, `p.Lys2_Leu3insGln`, `p.Trp4dup` |
| neighbouring residues replaced | deletion-insertion | `p.Lys2_Glu3delinsTrpTrp` |
| same length, a stop comes in after a changed residue | deletion-insertion up to the new stop; consequence "nonsense" | `p.Lys2_Glu3delinsTrpTer` |
| copy of the last residue placed just before the stop | duplication; consequence "inframe_insertion" | `p.Val2dup` |

**Null** where HGVS asks for something this program does not write:
- a stop-loss whose new stop lies inside the sequence given (the HGVS page's two wordings disagree
  on how to count it);
- changes separated by an unchanged residue (HGVS wants `p.[A;B]`);
- an in-frame insertion or deletion that brings in a stop further on, or loses the stop;
- an insertion just before the stop that is not a duplication: HGVS would flank it with Ter
  (`Val2_Ter3ins…`), a form its insertion page does not show. The consequence is still
  "inframe_insertion", not a stop loss.

**Parentheses.** HGVS asks for a *predicted* consequence to be written in parentheses, `p.(Val2Glu)`.
Every consequence here is predicted from DNA, but the parentheses are left out, as in 0.1.2. Add
them when reporting.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **HGVS strings.** 0.1.2 wrote:
  - `p.pos4_del` and `p.pos5_ins`, which are not HGVS;
  - `p.Met1Ile`, which HGVS says not to use;
  - `p.Glu2Asnfs` with no stop count;
  - `p.Leu3Terfs` for an immediate stop;
  - `p.Ter3Gln` with no extension;
  - `p.Lys2Trp` for a two-residue change, naming the first residue only.
- **Grantham's printed table**, not his formula. 0.1.2 computed each distance from Grantham's three
  properties and constants and rounded. That differs from his printed table for 45 of the 190
  pairs: by 1 for most (Ser/Arg 109 against 110), and by 10 for Asp/Trp (191 against 181).
- **Refused, where 0.1.2 gave a number:**
  - a CDS that does not start with ATG, is not whole codons, has a stop before its end, or does
    not end with a stop. 0.1.2 accepted ATG TAA GTG TAA and called a change after the first stop
    "synonymous, `p.Xaa3=`";
  - `ref_allele` equal to `alt_allele` (0.1.2: "synonymous");
  - an ambiguous base such as N (0.1.2: `p.Xaa2Glu`).
- **Position arithmetic is checked.** The end of the reference allele is computed with checked
  addition. 0.1.2 also refused the largest position tried (2^64 − 1), so this changes no reading
  that was tested.
- **New readings:** `protein_pos` (first changed residue) and `mut_protein_has_stop`.
- **Consequence names** are those of 0.1.2. A frameshift whose first changed residue is a stop
  stays "frameshift", although its HGVS string is the nonsense form.

## What a second witness should check

1. **HGVS against a reference tool.** A witness should run the same variants through Mutalyzer
   or VariantValidator. That covers the 3' rule on longer repeats, insertions that copy a
   non-adjacent stretch, and delins next to a duplication. The known answers cover each form
   once, mostly with HGVS's own examples.
2. **Grantham's table against the paper.** The 190 values were checked against one transcription
   (Wikipedia), not against the 1974 paper itself.
3. **The stop-loss count.** When a new stop lies inside the given sequence, this program writes
   nothing. If HGVS's intended count is confirmed, that case can be filled in.
4. **Scores for multi-residue changes.** BLOSUM62 and Grantham are null unless exactly one residue
   becomes one other residue. That is a choice, not a rule from a source.
5. **What it does not model:** splicing, the reading frame of a transcript (the input is taken as
   a CDS), alternative start codons, and genetic codes other than the standard one.

## Known answers (15 cases)

All were fixed before the new code ran: by hand translation, from HGVS's own examples, and from
the two tables. Every new case except the synonymous one failed on the 0.1.2 binary; the nonsense
case failed only on the new `protein_pos` reading.

1. GTG>GAG: `p.Val2Glu`, Grantham 121 (printed table), BLOSUM62 −2. Kept from 0.1.2, with its
   Grantham tolerance tightened from 1 to 0.
2. GTG>GTA: `p.Val2=` (kept).
3. GAG>TAG: `p.Glu2Ter`.
4. ATG>ATA: `p.Met1?`.
5. ATG GAA TCG TTA AAC TAA, G4 deleted, reads M N R \*: `p.Glu2AsnfsTer3`.
6. ATG GCC TTA GCA TAA, C5 deleted, reads M A \*: `p.Leu3Ter`.
7. MetLeuTrpTrpGlu to MetLeuTrpGlu: `p.Trp4del` (HGVS's example).
8. MetLeuTrpTrpGlu to MetLeuTrpTrpTrpGlu: `p.Trp4dup` (HGVS's example).
9. TAA>CAA at the end: `p.Ter3GlnextTer?`.
10. AAAGAA>TGGTGG: `p.Lys2_Glu3delinsTrpTrp`.
11. Asp to Trp: Grantham 181 from the table (191 from the formula).
12. Ser to Arg: Grantham 110 from the table (109 from the formula).
13. GTG inserted just before the stop of ATG GTG TAA: `p.Val2dup`, an in-frame insertion with the
    stop kept.
14. AAA inserted there instead: an in-frame insertion with a null description.
15. AAAGAA>TGGTAA in ATG AAA GAA TAA: `p.Lys2_Glu3delinsTrpTer`, nonsense.

Cases 13 and 14 were added after a review found that an earlier draft of 0.2.0 called any insertion
just before the stop a "stop_loss". 0.1.2 wrote `p.pos3_ins` for both, and "missense, `p.Lys2Trp`"
for case 15.

## Sources

- HGVS Nomenclature, protein recommendations: substitution, frameshift, extension, deletion,
  insertion, duplication, delins (https://hgvs-nomenclature.org/stable/recommendations/protein/,
  read 11 December 2026).
- R. Grantham, Science 185 (1974) 862, doi:10.1126/science.185.4154.862. The printed table was
  taken as transcribed in Wikipedia, "Amino acid replacement", table "Difference D for amino
  acids" (revision 1358073198 of 6 June 2026, downloaded 11 December 2026). All 190 values were
  compared with the program's table by a script, and all match. The paper was not opened.
- BLOSUM62 as in `seq_align` (NCBI file).
- No code was read from VEP, SnpEff, Mutalyzer or any other implementation.
