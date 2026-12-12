# Paper reproductions

Each folder here is one paper checked against its authors' public data, and published at
<https://invntr.dev/papers/>. A folder holds:

- `<name>.json`: the recipe. Every run behind the page's receipts, with its inputs and the readings it gave,
  and the instrument versions it was made with (`instruments`).
- `<name>.files/`: the data the recipe imports. A replay imports each file by its name, and the lab records its
  SHA-256 (an import receipt shows them). The recipe itself holds no hashes, so it does not refuse a changed file: keep
  the files byte for byte. Five files of `nature-659-h2` show why: a clone gives them Unix line endings, while the copies
  the recipe was saved from have Windows line endings. The readings are the same either way (checked 12
  December 2026), but their SHA-256 differ.
- `ledger.json`: the findings ledger. Every finding the checks made, each with its verdict and the reason,
  including the ones that did not hold.
- Sometimes a script that rebuilds the data files from the public archive (`rebuild_files.py`).

To replay a recipe, use the commands in the colophon at the foot of its page: they install the pinned
instruments from the registry and run the recipe in a fresh lab.

Each page also lists the instrument versions behind its receipts (`<name>-versions.json` beside the page)
and says when the repository has a newer version of one of them. A newer version means the receipts have not
been run with it, not that the numbers are wrong.

## Reproducing a paper again: start from the ledger

A new reproduction of a paper that is already here starts by reading its earlier ledgers. A ledger that
forgets a finding will raise it again as if it were new.

1. Read `ledger.json` in the paper's folder before you look at the data. Note every finding and its verdict.
2. Keep every earlier finding in the new ledger with its verdict: the confirmed ones, the ones that were true
   but harmless, and the overstated ones. Never strike one. If your work changes a verdict, keep the old one
   and add the new one with the reason and the date.
3. Add your new findings with their verdicts, and say which reproduction made each one.
4. If the paper has no ledger, its page says so. Your ledger is then the first one.

## Ledger format (`invntr-ledger-1`)

- `findings`: a list. Each finding has `n` (its number), `finding`, `verdict` and `reason`. Issue 04's
  findings also have `stage1_claim`, `receipts` (run ids on the page) and `archive` (the files and rows).
- `verdicts`: the meaning of each verdict, when the ledger uses a fixed set (Issue 04: confirmed, true but
  innocent, overstated, not reproduced). It is `null` when the verdicts are copied as a reviewer wrote them.
- `source`: where the findings were copied from, when the ledger was made from a report (Issues 01 to 03:
  the claim-by-claim table of the second model's report, copied without change; its SHA-256 is recorded).

- `corrections` (Issues 01 to 03, whose reports are published): our own list, not copied, of every correction and guardrail in the
  report (and each table row whose point no numbered item covers), each with `id` (the report's list and number, such as "Must fix 1"),
  `item`, `status` and `what` (what changed). The status is one of "applied before 11 December 2026", "fixed on 11 December 2026",
  "fixed on 12 December 2026", "does not apply any more" (the passage is gone) or "still open". When a status changes, `what`
  keeps what it said before and adds what changed and when. `corrections_note` says how the list was made. The page shows the
  list at the end of its ledger section and counts it in one sentence.

- `later_findings` (optional): our own findings made after the report, for example by replaying the recipe with a newer version
  of an instrument. A ledger copied from a report keeps its `findings` exactly as the report wrote them, so a later finding goes
  here instead, never into that table. Each has `n` (L1, L2, ...), `date`, `by` (what found it), `finding`, `verdict` and
  `reason`, `steps` when it is about recipe steps, and `instrument` and `version` when a newer version found it (the page's
  notice of newer versions then points to the finding on that instrument's line). `later_findings_note` says what the list is. The page shows them after
  the report's table and corrections.

`site/check.py` fails if a paper page has neither a ledger nor the plain statement that none was kept, if a ledger made from a
published report has no `corrections` list or the page does not show every item of it, and if the page does not show every
later finding.

## Moving a recipe to newer instrument versions

A recipe may pin only versions that are on the registry, because its page tells a stranger to install them from there.

1. In a fresh lab, install the newest listed version of each instrument the recipe pins (`invntr registry install NAME@VERSION`),
   then `invntr recipe run <recipe> --admit --study=<the recipe's name>`. Every step that differs is a reading that moved: find
   out why (the instrument's `NOTES.md` and its `PROVENANCE.md` row) before you accept it.
2. `invntr recipe save <the recipe's name> <file>` in that lab writes the new recipe: the new pins, the readings, and any input
   the new versions journal with its default. Check that the `.files/` folder it writes is byte for byte the old one.
3. Replay the new file in another fresh lab, on a Mac and on Linux, and compare the two labs with `invntr agree`.
4. `python3 site/refresh_receipts.py <paper> --lab <lab> --replay <lab>/run.json --kernel <invntr> --replayed <date> --write`
   refreshes the page's receipts and its replay block from that lab and prints every field that moved.
5. If a reading moved, add a later finding to the ledger saying what moved and why, and change every sentence of the page
   that quotes it.
