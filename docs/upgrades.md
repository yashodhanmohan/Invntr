# Planned upgrades: stage the next version

An instrument runs only with the exact files that passed its known answers in your lab. Before step 8, moving to a new version replaced the live files before running `invntr admit`. If the new version failed, the old admission disappeared too. Nothing could run until you put the old files back.

`invntr upgrade stage` lets you test the next version beside the shelf first. The admitted version keeps running during staging. This is step 8 of [issue #11](https://github.com/yashodhanmohan/Invntr/issues/11) ([design](designs/planned-upgrades.md)). **`invntr upgrade switch` (step 9) is not built yet.** Today you can stage, inspect status, and withdraw a staged upgrade.

## The commands

```text
invntr upgrade stage <name> --from=<folder> [--with=<name>,...] [--accept-loosened]
invntr upgrade status [<name>]
invntr upgrade withdraw <name>
```

Only the command line provides these commands. No MCP tool stages, switches, or withdraws an upgrade (see [Who can stage](#who-can-stage)).

### `stage`

```text
$ invntr upgrade stage scale --from=../scale-1.0.1
{"instrument": "scale", "registered": true, "group": ["scale"], "record": "r0041", "staged": "u7f3a0c1d9e2b4a68", ...,
 "note": "scale 1.0.1 is staged; scale 1.0.0 stays admitted and keeps running until it is switched (...)"}
```

Staging runs these steps in order:

1. **Check the live admission.** `scale` must have an admission matching the files on disk. The version in `--from` must be higher than the admitted `MAJOR.MINOR.PATCH` version. Each instrument holds at most one staged version.
2. **Find dependent instruments.** Staging includes every admitted instrument whose `hash_files` point inside the staged folder. Today that covers `drawing`, which reads `{dir}/../solid/bin/bench-solid`. Staging `solid` stages `drawing` too. Staging copies each dependent unchanged from the shelf unless you pass `--with=drawing`. With `--with=drawing`, it reads the folder named `drawing` beside `--from` (`../next/solid` and `../next/drawing`).
3. **Copy files into a mirror.** The kernel creates a mirror folder beside `instruments/` at `.invntr-staged/<id>/`. It copies the admitted files from the shelf into `from/` and verifies their fingerprints. It then copies the next versions into `next/`. It also copies every external `hash_files` file (such as `drawing`'s `solid/bin/...`) into `next/`. The mirror holds no symbolic links. Staging omits `bin/` and `target/` from source packages and builds them fresh inside the mirror. Thus staging never executes a prebuilt program planted inside `--from`.
4. **Grade the staged version.** The kernel runs the next version's own known answers inside the mirror. It then runs the admitted version's known answers against the next version's files. Both passes use `invntr admit` grading rules without touching `admissions.json`.
5. **Re-check staged fingerprints.** Every staged copy must match the exact fingerprint taken before grading started.
6. **Check for loosened assertions.** Staging runs the registry loosening check ([loosens-checks.md](loosens-checks.md)). It rejects widened tolerances, added tolerances, added `equals` keys, changed targets, or removed cases.
7. **Register `next`.** Under the register lock, the kernel reads `admissions.json` again and confirms the live admission did not change. It writes an `upgrade` record (`"step": "registered"`) to `journal.jsonl`. It then writes `"next"` into every group member's entry in `admissions.json`.

The kernel deletes `from/` after registration. The `next/` copy stays until you withdraw the upgrade or (in step 9) switch to it. `.invntr-staged/` writes its own `.gitignore` so git ignores mirror folders.

**When staging fails**, the kernel registers nothing and deletes the mirror. It leaves `admissions.json` untouched so the admitted version keeps running (design case D). Common refusal messages:

```text
scale 1.0.1 failed 1 of 2 known answers in staging (its own: 1 of 1 passed; 1.0.0's: 0 of 1 passed); nothing was registered and 1.0.0 stays admitted
scale 1.0.1 loosens its known answers: case "y = k x": y: now checked by equals instead of value; ... Nothing was registered and 1.0.0 stays admitted
drawing's fingerprint includes solid's files; drawing failed 2 of 4 known answers against solid 1.4.0. Stage both: --with=drawing and drawing's next version
scale is not admitted for the files on disk; there is nothing to upgrade from. Run invntr admit scale first
scale 1.0.0 is not newer than the admitted 1.0.1; a planned upgrade only goes up. To go back, put the old files in place and run invntr admit scale
scale already has a registered upgrade to 1.0.1 (r0041); run invntr upgrade withdraw scale first
```

`invntr upgrade stage` exits with code `2` when checks fail, and code `1` when staging cannot start.

**`--accept-loosened`.** Staging refuses loosened assertions or failed legacy cases unless you pass `--accept-loosened`. Use this flag to accept a corrected known answer or a changed input schema. The kernel records the loosening reasons in `next.loosens` and in the `registered` journal entry. The next version's own known answers must still pass.

### `status`

`invntr upgrade status` lists every staged instrument with its live version, staged version, and detected problems:

- the live admission changed after staging (via another `invntr admit`);
- `next` has no `registered` record in `journal.jsonl`;
- the staged files no longer match the fingerprint that passed grading.

`status` also lists unreferenced mirror folders under `"left_over"`. Left-over mirrors come from an interrupted stage run or an `invntr admit` overwriting an entry. (`invntr admit` removes `next`, including when run by an older kernel.)

### `withdraw`

`invntr upgrade withdraw` removes `next` from every group member, journals `"withdrawn"`, and deletes the mirror. If no `next` entry exists, it deletes any left-over mirrors for that instrument.

## What `next` looks like

```json
"scale": {
  "hash": "38544dbf...", "version": "1.0.0", "time": 1797004000.1, "cases": 1,
  "next": {
    "hash": "e75c4fe1...", "source_hash": "e75c4fe1...", "version": "1.0.1",
    "from_hash": "38544dbf...", "from_version": "1.0.0", "group": ["scale"],
    "stage": "u7f3a0c1d9e2b4a68", "staged": "/work/lab/.invntr-staged/u7f3a0c1d9e2b4a68/next/scale",
    "record": "r0041", "selftest_runs": ["r0039", "r0040"], "cases": 2, "old_cases_passed": 1,
    "loosens": [], "source": {"kind": "folder", "path": "/work/scale-1.0.1", "tree_hash": "e75c4fe1..."}
  }
}
```

- `hash` stores the fingerprint of the staged copy inside the mirror. Copying those files to a live shelf produces the identical fingerprint. The acceptance test verifies this for a script, a source package, a `{dir}/..` dependent, and `solid` plus `drawing` on macOS.
- `source.tree_hash` holds `source_hash` from the initial read of `--from`. Unchanged dependents record `"source": {"kind": "shelf", ...}`.
- The execution gate reads only the live `hash`. Commands that run, replay, review, or list instruments never alter `admissions.json` for `next`.

Staged runs record `"kind": "staged_selftest"` and `"upgrade": "<id>"` instead of `"selftest"`. They never admit an instrument on their own.

## What the copy protects, and what it does not

The kernel grades the staged version from its private copy inside the mirror. `{dir}` and `BENCH_INSTRUMENT_DIR` point into the mirror, and the mirror holds no links. Every file listed in `instrument.json` or `hash_files` resolves inside that copy. The sandbox uses the mirror in place of the live `instruments/` folder. Because macOS Seatbelt and Linux Landlock hide `$HOME`, a live shelf under `$HOME` stays hidden during staging. A live shelf outside `$HOME` (for example in `/tmp`) remains readable by explicit path.

- **Covered.** Edits to `--from` or the live shelf cannot affect a running staged selftest. This protects against file replacements, folder renames, shelf renames, and link retargeting during execution. Acceptance test section 27 exercises all five routes (the [pull request #53](https://github.com/yashodhanmohan/Invntr/pull/53) swap attacks). Over-mounting a live shelf is covered in the same way (not tested directly).
- **Files reached through `{dir}/..`.** Staging copies referenced sibling files (`drawing`'s `solid/bin/...`) as regular files into the mirror. Staging refuses any instrument whose `hash_files` escape the `instruments/` root. Sibling files omitted from `hash_files` do not enter the mirror, so their tests fail cleanly.
- **Not covered: the mirror itself.** The sandbox does not block a process running as you from modifying `.invntr-staged/<id>/`. The kernel hashes the mirror before and after grading and rejects runs whose files change mid-run. However, swapping a mirror file and restoring it before the run ends evades that check. Treat mirror permissions like `admissions.json`: only the kernel writes there; `git pull` and installers do not.
- **Not tested:** `uv`-managed instruments (none ship on the shelf today), Linux execution outside CI, and Windows.

## Who can stage

Only a local command running as you can stage or withdraw an upgrade. MCP sessions expose no `upgrade` tools. An MCP allowlist forbids edits that outlive a session or change all runs ([allowlist.md](allowlist.md)). An MCP session can still overwrite an admission through `invntr_registry_install` with `replace` and a selftest. `invntr upgrade status` then flags that the live admission changed after staging.
