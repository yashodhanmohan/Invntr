# `spectrum_clean`: clean an MS2 peak list

The steps run in this order:

1. **Window.** Keep peaks with `min_mz` ≤ m/z ≤ `max_mz` (no upper limit unless `max_mz` is
   given). Remove peaks with |m/z − `precursor_mz`| ≤ `precursor_window_da`.
2. **Merge.** Sort by m/z. A peak joins the group before it when it is within `merge_tol_da` of
   that group's intensity-weighted m/z; the group's m/z is then re-weighted and its intensity is
   the sum. Because the centroid moves, a run of closely spaced peaks can merge over more than
   `merge_tol_da` in total.
3. **Noise cut.** Drop peaks below `min_rel_intensity` × the most intense peak (a peak exactly
   at the cut stays).
4. **Top N.** Keep the `max_peaks` most intense; equal intensities go to the lower m/z.
5. **Scale.** `peaks` is [m/z, intensity × 100 / base peak]. The base peak is the most intense;
   among equals, the lowest m/z. `total_intensity` is the sum of the kept intensities before
   scaling.

Peaks with intensity 0 are counted as input and removed.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.1

- **No upper m/z limit by default.** 0.1.1's manifest gave `max_mz` 2000 by default, so a
  fragment above m/z 2000 was dropped unless the caller raised it (known answer 7).
- **The base peak tie goes to the lower m/z.** 0.1.1 took the highest m/z among equally intense
  peaks, while its top-N step kept the lowest (known answer 3).
- **Zero-intensity peaks are counted.** 0.1.1 dropped them before counting, so they were neither
  in `input_peak_count` nor in `removed_count` (known answer 6).
- **Refused, where 0.1.1 gave a number:** `max_mz` below `min_mz`; `min_rel_intensity` outside 0
  to 1; a negative `min_mz`, `merge_tol_da` or `precursor_window_da`; `precursor_mz` at or below
  0; `max_peaks` below 1 (0.1.1 returned an empty spectrum for `max_peaks` 0, and for a negative
  merge tolerance it silently merged nothing).
- Readings for any other input are the same as 0.1.1: checked on a 9-peak spectrum with every
  step active and on the 7 known answers' inputs, where the only differences are the base-peak
  tie (cases 3, 4, 7) and the zero-intensity count (case 6).

## What a second witness should check

1. **The merge rule.** Merging against a moving centroid is one choice among several (merge to
   the most intense peak, fixed bins, or a window around each peak). Different tools give
   different merged lists for the same input. A witness should check that the rule above is
   what they want, and try a run of peaks spaced just under `merge_tol_da`.
2. **The order of the steps.** The noise cut is relative to the base peak after the precursor is
   removed and after merging. Removing the precursor first makes a different base peak than a
   tool that cuts noise against the full spectrum.
3. **Profile data.** The instrument expects centroided peaks. A profile spectrum (many points
   per peak) is merged into peaks only as far as `merge_tol_da` reaches; it is not peak-picked.
4. **Large lists.** The largest known answer has 5 peaks. Time and memory for 100,000 peaks were
   not tested.
5. **Ties.** Ties go to the lower m/z in both top-N and the base peak (case 3). A tie between
   two groups that only become equal after merging was not tested.

## Known answers (7 cases)

All were fixed before the 0.2.0 code ran, by hand. With the 0.2.0 manifest on the 0.1.1 binary,
cases 3 and 6 fail (base peak 70 against 50; 1 input peak against 2). Case 7 passes there only
because the 0.2.0 manifest no longer sends the 2000 default; with 0.1.1's own manifest the
kernel sends `max_mz` 2000 and the peak at 2500 is dropped.

1. A split peak (137.023 and 137.025) merges to 137.024, the 0.5 % peak goes, the precursor goes
   (kept from 0.1.1).
2. 100.000 (300) and 100.008 (100) merge to $(100 \times 300 + 100.008 \times 100)/400 = 100.002$.
3. Three peaks of 30 at m/z 50, 70, 80 with `max_peaks` 2: 50 and 70 stay; base peak 50.
4. Window 100 to 200 and precursor 151 ± 1.0: 100 and 200 stay; 99.99, 150 and 200.01 go.
5. Base 100 and fraction 0.25: the peak of 25 stays, 24.9 goes.
6. A peak of intensity 0 is one input and one removed.
7. A peak at m/z 2500 stays when `max_mz` is not given.

## Sources

None: the steps are this program's own definitions, worked by hand. No code was read from any
other implementation.
