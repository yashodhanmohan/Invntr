# `plot`: a line plot of CSV columns, with the range of each column

`plot` reads a CSV (a file from an earlier run, or inline text), draws chosen columns against an x
column into `plot.png`, optionally one line per value of a group column and a second CSV overlaid
dashed. Its readings are counts and ranges: `points`, `series`, and `<column>_min` /
`<column>_max` for each y column. Published paper recipes call it and record those readings.

## What a second witness should check

The three known answers of 0.2.2 (three inline points, two groups, two skipped header lines) cannot
see any of these:

1. **What `points` counts.** It is the number of data rows after the header (blank lines
   dropped), including rows whose x is not a number. Those rows are not drawn. It is not the
   number of points drawn.
2. **Text that parses as a number.** Rust reads `inf`, `NaN` and `infinity` as numbers. In 0.2.2
   an `inf` cell made `y_max` null, and a `NaN` was ignored only by accident of `min`/`max`.
3. **An overlay with a group column it does not have.** 0.2.2 crashed (a panic, no error message).
4. **A byte-order mark** at the start of the file, as spreadsheet exports write it. 0.2.2 made it
   part of the first column's name, so `x: "x"` was "no column x".
5. **The log axis.** Values at or below 0 cannot be drawn and were dropped from the picture
   without a word, while the readings still include them.
6. **What the CSV reader does not do.** It splits on every comma, so a quoted field with a comma
   in it breaks the row. `skip_rows` is applied to the overlay as well. A repeated column name
   means its first column. The ranges are of the first CSV only, not the overlay.
7. **Whether `plot.png` is the same file on every machine.** It is drawn with integer pixel
   arithmetic from rounded coordinates; the two-machine check covers it.

## Version 0.2.3 (11 December 2026): what changed

- **Fixed:** an overlay missing the group column is refused with the column list (was a crash).
- **Fixed:** a byte-order mark before the header is dropped.
- **Fixed:** `<column>_min` / `_max` count finite numbers only; `inf` and `NaN` text is ignored.
- **New reading `warnings`:** rows whose x is not a finite number (counted in `points`, not
  drawn), and, with `logy`, how many values of each column cannot be drawn.
- **Narrowed claim:** the summary now says what `points` counts, that the CSV reader is a simple
  one, and that the overlay shares x, y, group and `skip_rows`.
- **What moves for inputs 0.2.2 accepted:** `<column>_min` / `_max` of a column holding `inf` or
  `NaN` text (now the range of its finite numbers; was null or included the infinity). Nothing
  else: every other reading's name, meaning and value, and the picture, are unchanged. (Checked by
  running the new known answers on both programs: only the `inf`/`NaN` case and the byte-order-mark
  case, which 0.2.2 refused, differ.) All 7 plot steps of
  the four paper recipes under `examples/papers/` give identical readings and a byte-identical
  `plot.png` on 0.2.2 and 0.2.3 (both programs run on each step's inputs). One of them, the helicene
  I–V curve on a log axis, now also warns that 4 current values are zero or negative and are not
  drawn, which was true before and unsaid.

## Known answers (7 cases)

Each is read off the data by hand before the run.

1. Three inline points, y from 0 to 4. (0.2.2)
2. Two groups of two points: two lines. (0.2.2)
3. Two metadata lines skipped: y from 1 to 9. (0.2.2)
4. No y given: every column but x is drawn. Columns a and b, one blank cell: a in [1, 3], b in
   [−2, 7], two lines, three rows.
5. `inf`, `NaN` and a row with x `abc`: five rows, y in [1, 5]. 0.2.2 gave `y_max` null.
6. A byte-order mark before `x,y`, with `x: "x"`: found, y in [2, 3]. 0.2.2 refused it.
7. Two groups times two y columns: four lines, a in [0, 2], b in [1, 3].

## What it does not do

- Quoted fields with commas, other separators, scatter or bar charts, a second y axis.
- It does not check that the overlay's x values match the first CSV's.
