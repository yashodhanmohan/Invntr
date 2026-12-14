# Paper reproductions

Each folder checks one published paper against the authors' raw data for <https://invntr.dev/papers/>. A paper folder holds:

- `<name>.json`: the recipe listing every step, its inputs, returned readings, and pinned instrument versions (`instruments`).
- `<name>.files/`: archived input data imported by filename. Labs check file hashes via import receipts. Keep files byte-identical (line endings in five `nature-659-h2` files change SHA-256 hashes under git LF conversion while readings match).
- `ledger.json`: the findings ledger storing every check finding, verdict, and explanation, including refuted items.
- Optional rebuild scripts such as `rebuild_files.py`.

To replay a recipe, copy the colophon commands at the foot of its paper page.

Each paper page reads `<name>-versions.json` to compare pinned versions against the repository. Newer repository versions mean receipts predate those updates, not that published results failed.

## Reproducing a paper again: start from the ledger

Start any follow-up reproduction by reading existing ledgers so previously settled or refuted claims stay documented.

1. Read `ledger.json` before examining data, and list every finding with its verdict.
2. Keep every earlier finding in the new ledger: confirmed, true-but-innocent, and overstated items alike. Never delete a finding; append updated verdicts with reason and date.
3. Add new findings with verdicts and name which pass produced each one.
4. When no ledger exists on disk, the page states that clearly, and your ledger becomes the first.

## Ledger format (`invntr-ledger-1`)

- `findings`: array of entries containing `n`, `finding`, `verdict`, and `reason`. Issue 04 also records `stage1_claim`, `receipts`, and `archive` source locations.
- `verdicts`: fixed verdict glossary map when enforced (Issue 04), or `null` when copying free-text reviewer verdicts.
- `source`: metadata recording provenance when importing an existing report table (Issues 01–03 record row counts, dates, and report SHA-256).
- `corrections` (Issues 01–03): our itemized list tracking every published report correction and guardrail (`id`, `item`, `status`, `what`). Allowed `status` strings are `"applied before 11 December 2026"`, `"fixed on 11 December 2026"`, `"fixed on 12 December 2026"`, `"does not apply any more"`, and `"still open"`. When updating a status, keep earlier history inside `what`. `corrections_note` describes the list, and the page summarizes counts in one sentence.
- `later_findings` (optional): new findings discovered after the published report, such as recipe replays on upgraded instruments. Never alter copied report `findings`; append new entries here with `n` (`L1`, ...), `date`, `by`, `finding`, `verdict`, `reason`, optional `steps`, and optional `instrument` + `version`. The page version notice links directly to matching `instrument` entries. `later_findings_note` describes this section.

`site/check.py` fails if any paper page omits its ledger status, hides a `corrections` entry, or omits a `later_findings` item.

## Moving a recipe to newer instrument versions

Recipes must pin versions published on the registry so strangers can install and replay them.

1. In a fresh lab, install listed instruments (`invntr registry install NAME@VERSION`) and run `invntr recipe run <recipe> --admit --study=<name>`. Investigate every changed reading against `NOTES.md` and `PROVENANCE.md` before accepting it.
2. Run `invntr recipe save <name> <file>` to update pins, defaults, and readings. Confirm `.files/` stays byte-identical.
3. Replay the updated recipe on macOS and Linux and compare with `invntr agree`.
4. Run `python3 site/refresh_receipts.py <paper> --lab <lab> --replay <lab>/run.json --kernel <invntr> --replayed <date> --write` to update receipts and print moved fields.
5. Add a `later_findings` entry for any changed reading, and update quoting prose on the page.
