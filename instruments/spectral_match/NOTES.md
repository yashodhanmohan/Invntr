# `spectral_match`: cosine similarity of two MS2 spectra

The instrument scores how alike two peak lists are:

1. Every pair (query peak, reference peak) whose m/z differ by at most `tol_da` is a candidate.
2. The candidates are taken in order of their intensity product, largest first. A pair is kept
   when neither of its peaks is used yet (greedy matching).
3. The cosine is the sum of the kept products over the product of the two spectra's norms,
   $\sum I_q I_r / (\lVert I_q \rVert\,\lVert I_r \rVert)$, on raw intensities.

With both precursor m/z given, the **modified cosine** also accepts pairs whose m/z differ by the
precursor difference (within `tol_da`). That finds analogues that differ by a modification.

`peak_coverage` is the fraction of query peaks matched; `intensity_coverage` the fraction of
query intensity matched.

## What this is and is not

- **Greedy, not the best matching.** Greedy can score below the best one-to-one matching of the
  same candidates. Known answer 5 shows a case where greedy gives 0.598 and the best matching
  0.977. Many published tools use the same greedy rule; some solve the matching exactly.
- **No intensity transform.** Many libraries take square roots of intensities or weight by m/z
  before the cosine. This instrument does neither, so its cosine is not comparable with theirs
  unless the caller transforms the intensities first.
- **Without precursors** the modified cosine is the plain cosine (shift taken as 0) and
  `precursor_shift_Da` is null.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

The arithmetic is unchanged: every reading 0.1.2 gave for a valid input is the same (checked on
the 6 known answers and a 5-peak pair with shifted peaks). What changed:

- **Refused, where 0.1.2 gave a number:**
  - a peak that is not [m/z, intensity], has a non-number in it, an m/z at or below 0, or a
    negative intensity (0.1.2 left it out without saying so);
  - a spectrum with no peak above zero intensity (0.1.2 gave cosine 0);
  - only one of the two precursor m/z (0.1.2 silently gave the plain cosine as the modified one);
  - a negative tolerance (0.1.2 matched nothing and gave 0).
- **New outputs:** `query_peak_count` and `ref_peak_count`, the peaks used (zero-intensity
  peaks are left out). `modified_matched_peaks`, `modified_intensity_coverage` and
  `precursor_shift_Da` were already given; the manifest now lists them.

## What a second witness should check

1. **Another tool's score.** No known answer compares with a published library score. A witness
   should take two spectra, transform intensities the same way in both tools (none here), and
   compare this cosine with a reference implementation's greedy cosine.
2. **Ties in the greedy order.** Equal intensity products are taken in query order, then
   reference order. Another tool may break ties differently and match other peaks.
3. **Tolerance at the edge.** A difference written as 0.01 is often 0.010000000000005 in floating
   point, so a pair exactly `tol_da` apart may or may not match. Known answer 5 uses 0.011 to stay
   clear of that edge.
4. **The modified cosine's double counting rule.** A pair counts once even when it matches both
   directly and by the shift; a peak can be used by only one pair. That was checked in case 6,
   not with overlapping direct and shifted candidates for the same peak.
5. **Precursor peaks.** Peaks at or near the precursor are not removed here (use
   `spectrum_clean` first). They can dominate the cosine.

## Known answers (6 cases)

Cases 3-6 were fixed before the 0.2.0 code ran, by hand (case 5's value by 40-digit decimals).
All 6 pass on the 0.1.2 binary: its arithmetic was right, its defects were the refusals above.
While writing case 5 its value was first mistyped in the manifest (0.5982302); the run showed the
mismatch, and the value was corrected to the decimal computation made before the run,
0.5982344899, not to the instrument's output.

1. Identical spectra: cosine 1, coverage 1 (kept from 0.1.2).
2. A spectrum shifted by $\mathrm{CH_2}$ (+14.01565): cosine 0, modified cosine 1 (kept).
3. (3, 4) against (4, 3) at the same m/z: $24/25 = 0.96$.
4. One shared peak of three and two: $1/\sqrt 6$, coverage 1/3.
5. Greedy against the best matching: $9/(\sqrt{13}\sqrt{17.41}) = 0.5982345$.
6. One direct and one shifted match: cosine 1/2, modified cosine 1.

## Sources

The cosine and the modified cosine are standard (the modified cosine as used for molecular
networking; recalled, no source opened). No code was read from matchms, GNPS or any other
implementation.
