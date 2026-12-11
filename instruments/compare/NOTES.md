# `compare`: two tables of numbers, cell by cell

`compare` takes a reference table and a measured table (objects of rows, each row an object of
named numbers) and reports, for every cell present in both, the relative error
$(\text{measured} - \text{reference})/|\text{reference}|$ in per cent, the worst cell, and whether
every cell is within `tolerance_rel` (default 0.025). Published paper recipes use it to check a
replay against the paper's numbers, often with `tolerance_rel` 0 (exact equality).

## What a second witness should check

The two known answers of 0.1.2 (102 against 100, and 97 against 100 with a skipped row) cannot see
any of these:

1. **A reference of exactly 0.** The relative error has no value there. 0.1.2 skipped such a cell
   without a word, so a table with reference 0 and measured 5 passed. (Fixed in 0.1.3, see below.)
2. **The sign convention with negative references.** The error divides by $|\text{reference}|$, so
   a measured value above a negative reference is a positive error. A program dividing by the
   signed reference would flip the sign.
3. **The edge of the tolerance.** Is a cell exactly at the tolerance within or outside? Recipes
   with `tolerance_rel` 0 depend on 0 meaning exact equality, down to the last bit.
4. **What is skipped silently.** Rows or columns in one table only, text values (even `"1.5"`),
   true/false, null. A `columns` list naming a column that is not there.
5. **Two cells with the same name.** The cell name is the row name, a space, and the column name,
   so row `a b` with column `c` and row `a` with column `b c` are both `a b c`. 0.1.2 kept one,
   counted one, and could show the wrong cell as the worst. (Refused in 0.1.3.)
6. **Very large numbers.** $1\times10^{308}$ against $-1\times10^{308}$ overflows the difference.

## Version 0.1.3 (11 December 2026): what changed

- **Reference 0, measured not 0:** the cell is now reported (`error_pct` null, `ok` false), the
  table fails (`all_within` false), the cell is named as `worst`, `max_abs_error_pct` is null (the
  error has no bound) and a warning says why. Before, the cell was skipped and the table could pass.
- **Reference 0, measured 0:** still skipped, not counted in `compared`. This keeps every
  published recipe's readings identical (one Nature replay compares a 0 against a 0).
- **Two cells with the same name:** refused, with a hint to rename a row or column.
- **A `columns` entry that matches nothing:** a warning names it. A `columns` entry that is not
  text (for example a number) is refused; 0.1.2 dropped it silently.
- **Overflow:** when the difference overflows, the error is computed as
  $\text{measured}/|\text{reference}| - \mathrm{sign}(\text{reference})$, the same quotient taken
  apart. $10^{308}$ against $-10^{308}$ now gives $-200$ %, not an empty error.
- **Unchanged:** the formula, the key names and the shape of every reading. All 14 compare steps of
  the four paper recipes under `examples/papers/` give identical readings on 0.1.2 and 0.1.3
  (checked by running both programs on each step's inputs).

## Known answers (7 cases)

Each is arithmetic worked by hand before the run.

1. 102 against 100: +2 %, within 2.5 %. (0.1.2)
2. 97 against 100: −3 %, outside; a row and a column present in one table only are skipped. (0.1.2)
3. −49 against −50: $(−49 + 50)/50 = +2$ %. Tests the sign convention.
4. `columns: ["x"]`, 103 against 100 at `tolerance_rel` 0.03: one cell compared, exactly 3 %, and
   within. Tests the filter and that the bound is inclusive ($3/100$ and the literal 0.03 round to
   the same double).
5. 0 against 0.5: the table fails, `worst` is that cell, `max_abs_error_pct` is null. Fails on
   0.1.2, which passed the table.
6. 0 against 0 next to 4 against 5: one cell compared, +25 %. Pins the unchanged skip.
7. `tolerance_rel` 0, 2 against $2 + 2^{-51}$ (one unit in the last place): the error is
   $100 \cdot 2^{-52}$ % $= 2.220446049250313\times10^{-14}$ %, and the table fails. Exact
   equality really is exact.

## What it does not do

- It does not compare text, booleans or nested objects; they are skipped.
- It does not say which rows were missing from the measured table; check `compared`.
- An absolute tolerance (for values near 0) is not offered.
