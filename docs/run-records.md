# What a run record's fingerprint proves

This is on `main`. The released kernel 0.2.3 does not check the files again after a run: read an
`ok` record from 0.2.3 or earlier as "the gate saw these files before the program started", and
nothing more. This page answers [issue #38](https://github.com/yashodhanmohan/Invntr/issues/38).

## The fingerprint in a record

Every run record has `instrument_hash`: one SHA-256 over the instrument's files. It covers the
instrument's folder, every program named in the manifest's `hash_files`
(also programs outside the folder, such as `drawing`'s `{dir}/../solid/bin/bench-solid`), and,
for a package built from source, the programs this machine built. `version` is read from the same
bytes of `instrument.json` that went into the hash, at the same moment.

Left out of the fingerprint, inside the folder: `__pycache__/` folders and `*.pyc` files,
`.DS_Store`, and, for a package built from source, everything under `bin/` and `target/` except
the programs the package names (`crates/registry-core/src/fingerprint.rs`).

## What it proves

For a record with `"status": "ok"`, made by a kernel that has this check:

1. **Before the program started**, the files had this fingerprint, and the gate let them through:
   they had passed their known answers in this lab (`invntr admit`). A selftest run itself is the
   exception: it runs with the gate off, because it is how files get admitted.
2. **After the program ended**, the files had the same fingerprint again. The kernel takes it with
   the same function, before it reads `result.json` or any output file.

So a reading in an `ok` record came from a program whose files were the admitted files at the start
of the run and at its end.

## When the files change during a run

If the fingerprint after the run is not the one the gate let through, the run is **failed**:

```json
"status": "failed",
"error": "the instrument's files changed while it ran (from 38544dbfe68f to e75c4fe110d7); its readings are not kept",
"hint": "run it again once the instrument's files stop changing; the gate checks the files as they are then, and refuses them if they have not passed their selftest",
"error_source": "files_changed",
"instrument_hash": "38544dbfe68f…",
"version": "1.0.1",
"instrument_hash_after": "e75c4fe110d7…",
"version_after": "1.0.2"
```

- **Kept:** the fingerprint and version the gate saw (`instrument_hash`, `version`), the ones found
  after (`instrument_hash_after`, `version_after`; both `null` when the files cannot be
  fingerprinted any more, for example a program was deleted, and the error then says why), and the
  program's log (`log`).
- **Not kept:** no `values`, no `files`, no `output_hash`, no `stderr_tail`. The output files are
  not put in the lab's store at all. So no reading and no output file of the run can reach a
  sweep's table, a study, a report or a published page.
- **The log is kept**, as for any failed run: what the program printed, whichever files it came
  from. It is read only on request (`invntr file <run> log`, `invntr_file`, `invntr export`);
  pages and reports do not include logs, and a blind review cannot read them.
- **This check comes first.** It wins over every other way a run can end: a timeout, a crash, or
  the instrument's own refusal.
- **`error_source` is `"files_changed"`, never `"instrument"`.** A known answer that expects a
  refusal passes only on the instrument's own refusal, so a program swapped in mid-run cannot pass
  one by refusing with the right words ([known-answers.md](known-answers.md)).

What each part of the lab does with such a run:

| Where | What happens |
|---|---|
| `invntr run`, `run_<name>`, `invntr_run` | The run is failed as above. Over MCP its error class is `execution_error`, its reason `files_changed`, and its next step is **the same call again**. The reply carries `error_source`, `instrument_hash` and `instrument_hash_after`. |
| A sweep | The member is failed and counted under `failed_by_status`, with its error in the sweep's table and `errors`. It adds nothing to the statistics; `table.csv` gets a row for it with its status and error and no readings. The other members run as before. (Stopping the rest of a sweep when its files change is plan step 7, not this.) |
| A calibration | The trial is failed, so the search cannot judge that point and moves away from it. The calibration adds a warning naming how many runs failed this way, and its `ok` is then `false`: run it again. |
| A selftest (`invntr admit`, `invntr_selftest`) | The case fails, so nothing is admitted, and any earlier admission of the instrument is removed (as for any failed selftest today). The selftest also fails when a case ran whole on other files, or when the files moved after the last case (these two are not tested: no test can make them happen on cue from outside). Its output then says `"admitted": false`, `"files_changed": true` and why; over MCP the reason is `files_changed` and the next step is the selftest again. `"admitted"` now says what the register holds: before, a selftest whose files moved after its last case said `true` and admitted nothing. |
| A replay | The replay is failed, and its report says so, with `error_source`. Nothing is compared. |
| A recipe step | The step is failed, with the error; the steps that need its readings are skipped, as for any failed step. |

## What it does not prove

- **Files swapped and swapped back while the program runs.** A check at the end sees the files as
  they are at the end. If they were replaced and put back before the program ended, the record
  looks like any other. Not seen, not tested.
- **Python bytecode planted in the folder.** `__pycache__/` and `*.pyc` are left out of the
  fingerprint, but Python still loads them: an unchecked `__pycache__/helper.cpython-313.pyc`
  beside an admitted `helper.py` runs in its place, and the fingerprint does not move. An
  independent reviewer showed it on 12 December 2026: an admitted instrument with `K = 3` in its
  helper returned the answer for `K = 99`, recorded `ok`. The kernel sets
  `PYTHONDONTWRITEBYTECODE`, which stops Python writing such files, not reading them. Not fixed:
  [issue #42](https://github.com/yashodhanmohan/Invntr/issues/42).
- **A file system whose change time cannot be trusted.** The kernel caches each file's hash in the
  process (`sha256_file` in `src/lab.rs`), keyed by the file's size, modification time, inode and
  change time, all read from the open file. An edit in place that keeps the size and sets the
  modification time back is still seen, because the change time moves and a program cannot set
  it; a unit test makes exactly that edit. Not seen: such an edit on a file system that reports
  no change time or lets it follow a modification time a program can set (FAT, exFAT, some
  network mounts), on Windows (the change time is not read there), or one that lands in the same
  clock tick as the gate's own reading on a file system with one-second times (HFS+, ext3). Not
  tested on any of those.
- **Programs the instrument leaves running.** The check runs when the instrument's own process
  ends. A child process it left behind is not waited for, and could still write `result.json` or
  an output file between the check and the kernel reading them. Not tested; it needs a program
  built to do it.
- **Anything outside the fingerprint.** A program can read things the fingerprint does not cover:
  the Python interpreter and its packages, system libraries, a program found on the `PATH`. A
  record says nothing about those.
- **That the record itself was not edited.** The journal is a file on the lab owner's machine. The
  check stops a run from claiming the wrong files by accident or through a tool that swaps files;
  it is not proof against the lab's owner.

## Would running from a private copy close the gap?

Not built. The idea: at the gate, copy the fingerprinted files into the run's own folder, take the
fingerprint of the copy, and run the program from the copy. A swap at the live path then changes
nothing the program reads. What the code says it would take:

- **The paths.** `{dir}` and `BENCH_INSTRUMENT_DIR` point at the live folder today
  (`Instrument::expand`, `sandbox::prepare`). Programs find their helpers through them:
  `bench-solid` finds `solidcraft-cli` (`packs/core/src/bin/bench-solid.rs:569`), `bench-circuit`
  finds `ngspice` (`bench-circuit.rs:1095`), and `bench-drawing` finds `../solid`
  (`bench-drawing.rs:203`, `:240`). The copy must keep the shelf's layout, siblings included, and
  both must point at it.
- **`drawing`.** Its `hash_files` reach into `solid` (`{dir}/../solid/bin/...`). Those files must be
  copied too, not linked back to the live shelf, or the gap is open again for them.
- **`{bench_bin}` programs** live beside the kernel, outside any instrument folder. They would need
  copying and the command rewritten to the copy. No manifest on the shelf uses `{bench_bin}` today.
- **Python run by `uv`.** The kernel finds a script's environment by the script's path
  (`find_synced_uv_python`, `src/sandbox.rs:75`). A copy at a new path each run would make uv build
  a new environment each run. No instrument on the shelf uses `uv` today.
- **The sandboxes.** The run's folder is already readable and writable inside every sandbox
  (Seatbelt and bubblewrap in `src/sandbox.rs`, Landlock in `src/landlock_sandbox.rs`), so a copy
  there needs no new rule. But both also let a program read the whole live instruments folder, so a
  program that reads a live path on its own still could. The program can also write to its copy;
  the check at the end would see that.
- **Who it stops.** The same user who can swap files at the live path can swap them in the copy.
  A copy stops tools and installers that replace files at the live path (`git pull`, `rsync`, an
  installer, a planned upgrade's switch), not a person set on it.

The cost, measured on the largest instrument on the shelf, `solid` (263 MB in 10 files, almost all
of it one program). The Linux machine's `solid` has no `solidcraft-cli`, so there the numbers are
for a stand-in of the same size: a Python instrument with one 263 MB data file.

| | Mac (arm64, APFS) | Linux (x86-64, ext4) |
|---|---|---|
| Copy of the folder, byte by byte | 0.06 to 0.14 s | 0.076 s |
| Clone (copy on write) | 0.007 s | not offered by ext4 |
| Hard links | 0.004 s | under 0.001 s |
| Fingerprint of files never hashed in this process (a fresh copy) | 0.58 to 0.63 s | 0.091 s |

Hard links are cheap, but they share the file with the live shelf: a rename swap leaves the copy
alone, an in-place write changes both. A clone is safe and cheap, but only on file systems that
offer it. A real copy plus the fingerprint of the fresh copy costs about 0.7 s per run of `solid`
on the Mac and 0.17 s on Linux: about 700 and 170 seconds of work on a sweep of 1,000 members,
unless the copy is made once per sweep and the bytes are hashed while they are copied. Every run
would also write the instrument's size to disk again (263 MB for `solid`), where a clone or a
shared snapshot does not.

**Recommendation: not as the next step.** The gap it closes needs the files to be put back before
the program ends, which a tool replacing files does not do by accident. The plan's own steps come
first and cover the common cases: one version per sweep and calibration (plan step 7), and a
switch that waits for running work (plan step 9). If a private copy is wanted later, the staged
mirror of plan step 8 (`.invntr-staged/`, outside `instruments/`, with the shelf's layout) is the
natural place to build it: a read-only snapshot per fingerprint, made once and shared by every run
of that version.

## What the check costs

The kernel takes the fingerprint twice per run now: at the gate, and after the program ends. Both
use the same function (`Instrument::fingerprint`) and the same per-process cache of file hashes,
so the second one walks the folder, reads `instrument.json` again and checks the other files'
size, times and inode. Measured on a Mac (arm64), with `solid`:

- `invntr run solid`, a new process each time: the gate's fingerprint 0.58 to 0.63 s (every file
  hashed), the one after 0.46 to 6.3 ms (five runs).
- A sweep of 1,000 `solid` members, 4 at a time: the 1,000 fingerprints after the runs took
  0.81 s of work in all (median 0.52 ms, slowest 27 ms). The whole sweep took 17.7 to 19.0 s with
  the check and 18.5 to 21.7 s without it (three runs each): the difference is lost in the noise.
- On Linux (x86-64), with the 263 MB stand-in: the gate's fingerprint 0.091 s, the one after
  0.05 to 0.08 ms; over a sweep of 1,000 members, 0.072 s in all.

## Tests

- `cargo test`: `run::tests` runs real programs that wait, with their files swapped before they
  read them, and checks: the record, the journal and the store; a selftest whose files change in a
  case does not admit; a swapped-in program that refuses does not pass a refusal case; a replay;
  files that cannot be fingerprinted after the run; a calibration's warning. `mcp::tests` checks
  the MCP reply, error class and next step, for a run and for a selftest. Each fails without the
  change.
- `tests/e2e.py`, section 22: three sweeps, each with one member held mid-run by its own program (it
  writes `started` and waits for a file `release`; no sleep is guessed at). The files are replaced
  by an admitted version while the program runs, by a version never admitted while it runs, and
  after the gate but before the program has read them. Each held member is failed, and its reading,
  a marker no other text holds, is in no record, sweep table, sweep file, study, store object or
  published page; what it printed is only in its kept log. Section 21's two held members are
  failed too.
- Not tested directly: inside `invntr admit`, a known-answer case that ran whole on other files.
  (Files that move after the last case are covered, by the MCP selftest test.) An independent
  reviewer triggered the first by hand: both cases failed and nothing was admitted.
- A registry verification job whose package files change on the verifier's machine reports
  nothing, so the job stays open; a failed known answer would have counted against the author.
  Read from the code, not run.
