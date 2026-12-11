# `motif_scan`: position weight matrix scan

The instrument takes:
- a position frequency matrix: an object with A, C, G and T arrays of counts. These are the
  numbers of a JASPAR matrix; the JASPAR file format itself is not read.
- a pseudocount.

It turns each column into probabilities, $p = (n + \text{pseudocount}) / (N + 4\,\text{pseudocount})$,
and each probability into a log-odds score against a uniform background, $\log_2(p / 0.25)$.

Every window of the sequence (and of its reverse complement, unless `scan_both_strands` is false)
gets the sum of its scores $s$ and a relative score,
$(s - s_{min}) / (s_{max} - s_{min})$, between 0 and 1. A window is a hit when its relative score
is at least `min_rel_score`.

- Hits are sorted by relative score. On a tie, plus-strand hits come first, then left to right.
- A minus-strand hit is placed at its leftmost forward-strand base.
- The information content is $\sum (2 - H)$ over the columns, with $H$ the entropy (bits) of the
  probabilities **after** the pseudocount. With pseudocount 0 it would be the textbook value.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Refused, where 0.1.2 gave a number:**
  - a zero probability (pseudocount 0 with a zero count). Its log-odds score is $-\infty$; 0.1.2
    then reported 0 hits and an information content of 4.0 bits for a 2-column matrix;
  - a negative count, or an entry that is not a number. 0.1.2 read "x" as 0 and accepted −1;
  - a matrix with no information, where every window scores the same. 0.1.2 divided by a floor of
    $10^{-12}$;
  - a letter that is not a nucleotide (0.1.2 scanned a protein sequence and found 0 hits);
  - `min_rel_score` outside 0 to 1, a negative pseudocount, and keys other than A, C, G, T.
- **`skipped_windows`** counts windows not scored because they hold an ambiguous letter, counted
  once per strand scanned. 0.1.2 skipped them silently.
- The summary no longer claims "JASPAR format".

## What a second witness should check

1. **A published motif and site.** No known answer is a JASPAR matrix scored on a published
   binding site. A witness should take one (for example a JASPAR CORE matrix and a footprinted
   site) and compare the score with another scanner that uses the same pseudocount and a uniform
   background.
2. **The background.** It is always uniform (0.25 each). Genomes are not; a GC-rich background
   changes every score. There is no background input.
3. **The relative score's meaning.** It is linear between the worst and best possible window, as
   in many scanners. It is not a p-value, and 0.8 means different things for a short and a long
   motif.
4. **Palindromes.** A palindromic site is reported twice, once per strand, at the same position.
5. **Information content with a pseudocount.** It is lower than the textbook value from raw
   counts. A witness comparing with JASPAR's logos should expect a difference.

## Known answers (4 cases)

All were fixed before the new code ran, in closed form. Case 4 failed on the 0.1.2 binary only on
the new `skipped_windows` reading. Cases 2 and 3 pass on 0.1.2: its arithmetic was right; its
gaps were the refusals above, checked by direct runs.

1. TATAAA in a GC background: one hit at 6, relative score 1 (kept from 0.1.2). Its information
   content is now checked exactly: $6\,(2 + p_M\log_2 p_M + 3p_m\log_2 p_m)$ with
   $p_M = 100.01/100.04$ and $p_m = 0.01/100.04$, 11.97349521943 bits (was 11.98 ± 0.05).
2. A 2-column matrix by hand, pseudocount 1:
   - scores 1, 0, −1, −1 and −1, −1, $\log_2 2.5$, −1;
   - best window AG $= 1 + \log_2 2.5$; CG at relative score $(\log_2 2.5 + 2)/(\log_2 2.5 + 3)$;
   - information content $0.25 + (2 + \tfrac58\log_2\tfrac58 + \tfrac38\log_2\tfrac18)$.
3. AAG on the minus strand of CCCTTCCC: one hit at forward position 3.
4. AGNAG with the matrix of case 2: two hits; the two windows holding N are skipped.

## What makes this instrument thin

Four known answers, but only cases 1 and 3 resemble real use. No published matrix-and-site value
is among them (see check 1).

## Sources

The log-odds position weight matrix and its information content are textbook definitions (for
example Stormo, Bioinformatics 16 (2000) 16, recalled and not re-opened). No code was read from
MEME/FIMO, Biopython or any other implementation.
