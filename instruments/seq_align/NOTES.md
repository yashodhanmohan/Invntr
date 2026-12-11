# `seq_align`: pairwise alignment with a linear gap penalty

The instrument aligns two sequences by dynamic programming:
- **Needleman-Wunsch** for `global` (end to end);
- **Smith-Waterman** for `local` (the best-scoring stretch).

Every gap column costs the same `gap_penalty`: a **linear** gap model, with no separate cost for
opening a gap. Most published tools (BLAST, EMBOSS needle and water) use affine gaps, so their
scores differ from these.

- **Proteins** are scored with BLOSUM62, the NCBI file (20 amino acids plus B, Z, X, *).
- **DNA/RNA** is scored with `match_score` and `mismatch_score`. U is read as T. N and the other
  IUPAC ambiguity letters are always a mismatch, even against themselves.

## What is unique and what is not

The optimal **score** is unique. The **alignment** often is not: several alignments can reach the
same score. This instrument picks one by a stated rule:
- Each cell keeps the first of diagonal, gap in b, gap in a that reaches its best value.
- The global alignment is traced back from the last cell.
- The local one is traced from the first cell, row by row, that holds the best score, and stops at
  a cell whose score is 0.

`identity_pct`, `gaps`, `cigar`, the positions and the aligned strings belong to that one
alignment. Another tool with another tie rule can report a different identity for the same
score.

`identity_pct` is identical letters over all alignment columns, gaps included. X, B, Z and DNA
ambiguity letters never count as identical.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Local alignments stop at a zero cell.** 0.1.2 traced back through cells whose score was exactly
  0, adding a stretch that contributes nothing. ATGG against ACGG reported ATGG/ACGG at 75%
  identity instead of GG/GG at 100%, with the same score (known answer 4).
- **X, B, Z and \* follow the NCBI table.** 0.1.2 scored any letter outside the 20 as +1 against
  itself and −4 against anything else, so X/X was +1 where NCBI has −1 (known answer 8).
- **U is read as T** in DNA mode. 0.1.2 scored U against T as a mismatch (known answer 6).
- **Refused, where 0.1.2 gave a number:**
  - a positive gap penalty (0.1.2 aligned ACGT with ACGT as ----ACGT/ACGT---- for a score of 24);
  - a mode or type not in the list (0.1.2 read "Local" as global);
  - a score outside −100 to 100 (0.1.2 cut $2^{32}+2$ to 2 without notice);
  - a protein letter outside the NCBI alphabet, such as U;
  - tables over 25 million cells.
- **New readings:** `a_start`, `a_end`, `b_start`, `b_end` (1-based, inclusive). The aligned
  strings are now declared outputs. An empty local alignment gives null identity and positions.

## What a second witness should check

1. **A published alignment.** No known answer is a textbook or paper example, because those use
   affine gaps or BLOSUM50. A witness could take one that uses a linear gap and BLOSUM62, or check
   these scores against another implementation run with linear gaps.
2. **The tie rule.** Check that `aligned_a`/`aligned_b` are an optimal alignment (their column
   scores sum to `score`). They need not be the alignment another tool prints.
3. **Long sequences.** The largest test is 10 letters. A witness should check memory and time near
   the 25-million-cell limit (two 5,000-residue proteins), and that the score stays exact there.
4. **The local alignment when two maxima tie.** This instrument takes the first in row-major order.
5. **Mixed alphabets.** A protein sequence given with `seq_type: "dna"` is refused only if it
   holds a letter outside the nucleotide and ambiguity alphabet. Many amino-acid letters
   (A, C, G, T, N, R, ...) pass, so a protein run as DNA can align without error.

## Known answers (8 cases)

All were fixed before the new code ran, by hand. Cases 4, 6 and 8 failed on the 0.1.2 binary.

1. PAWHEAE against itself, BLOSUM62: $7 + 4 + 11 + 8 + 5 + 4 + 5 = 44$ (kept from 0.1.2).
2. ACGTACGT against ACGTGCGT (match 2, mismatch −1): 13 (kept).
3. ACGT against AGT (match 1, mismatch −1, gap −2): the unique best is A-GT, score 1.
4. Local ATGG against ACGG (match 2, mismatch −2, gap −3): score 4. The table by hand has a zero
   after T/C, so the alignment is GG/GG at positions 3-4.
5. CW against CY, BLOSUM62: $9 + 2 = 11$.
6. ACGU against ACGT: identical, score 8.
7. AA against A: two best alignments score −1; the tie rule gives -A.
8. AXA against AXA, BLOSUM62: $4 - 1 + 4 = 7$, identity 2 of 3.

The BLOSUM62 values used by hand were read from the NCBI file itself. A unit test in
`packs/science/src/bio.rs` checks that the table is symmetric.

## Sources

- S. Henikoff and J. G. Henikoff, PNAS 89 (1992) 10915 (BLOSUM62), as distributed by NCBI:
  https://ftp.ncbi.nlm.nih.gov/blast/matrices/BLOSUM62 (downloaded 11 December 2026). The
  program's table was transcribed from that file by a script, and its 20 × 20 part equals the
  table in 0.1.2 entry for entry.
- S. B. Needleman and C. D. Wunsch, J. Mol. Biol. 48 (1970) 443; T. F. Smith and M. S. Waterman,
  J. Mol. Biol. 147 (1981) 195. The algorithms are textbook; the papers were not re-opened.
- No code was read from EMBOSS, Biopython, parasail or any other implementation.
