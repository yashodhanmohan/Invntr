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

Every run record also has `source_hash`, from the same read of the files. For a script it is
`instrument_hash`. For a package built from source it is the hash of the source alone, without the
programs this machine built: the `source_hash` that `invntr admit` reports and the registry signs.
A rebuilt program with other bytes changes `instrument_hash` and leaves `source_hash` alone.
For a compiled pack outside a source package (its programs named in `hash_files`), `source_hash` is
`instrument_hash` and so differs between machines. A refused record carries both, or both as `null` when no fingerprint could be taken. Records
made before this have no `source_hash`; the record of a sweep or a calibration as a whole does not
have it yet, only its runs.

Left out of the fingerprint, inside the folder: `__pycache__/` folders and `*.pyc` files,
`.DS_Store`, and, for a package built from source, everything under `bin/` and `target/` except
the programs the package names (`crates/registry-core/src/fingerprint.rs`). Python would load the
first two in place of the source, so the kernel refuses a folder holding any file the fingerprint
leaves out: see [A closed folder](#a-closed-folder) (issue #42).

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
| A sweep | The member is failed and counted under `failed_by_status`, with its error in the sweep's table and `errors`. It adds nothing to the statistics; `table.csv` gets a row for it with its status and error and no readings. The members after it are refused: a sweep runs one version ([below](#one-version-per-sweep-and-calibration)). |
| A calibration | The trial is failed, so the search cannot judge that point and moves away from it. The calibration adds a warning naming how many runs failed this way, and its `ok` is then `false`: run it again. The trials after it are refused: a calibration runs one version ([below](#one-version-per-sweep-and-calibration)). |
| A selftest (`invntr admit`, `invntr_selftest`) | The case fails, so nothing is admitted, and any earlier admission of the instrument is removed (as for any failed selftest today). The selftest also fails when a case ran whole on other files, or when the files moved after the last case (these two are not tested: no test can make them happen on cue from outside). Its output then says `"admitted": false`, `"files_changed": true` and why; over MCP the reason is `files_changed` and the next step is the selftest again. `"admitted"` now says what the register holds: before, a selftest whose files moved after its last case said `true` and admitted nothing. |
| A replay | The replay is failed, and its report says so, with `error_source`. Nothing is compared. |
| A recipe step | The step is failed, with the error; the steps that need its readings are skipped, as for any failed step. |

## One version per sweep and calibration

A sweep or a calibration fingerprints its instrument once, at its gate, and keeps that fingerprint
and version in its own record: `swept_instrument_hash` and `swept_version`, or
`calibrated_instrument_hash` and `calibrated_version` (these fields were there before). Every
member or trial is checked against that fingerprint before anything starts. A member whose files
are other ones is refused, even when the new files are admitted (issue #11, rule 10 of
[planned upgrades](designs/planned-upgrades.md)). From the acceptance test, section 21:

```text
"status": "refused", "refusal": "other_version", "version": "1.0.1", "instrument_hash": "e957783332af...",
"error": "this sweep started on vs 1.0.0 (e56b9fb09bb8); its files are now 1.0.1 (e957783332af). A sweep runs one version: its finished members are kept; run the sweep again for the rest"
```

- **Before the gate.** For files edited and never admitted, this message now takes the place of
  `vs changed since it passed its selftest`. Files put back byte for byte before a member starts
  pass the check: they are the files the sweep started on.
- **The sweep's record** adds a warning: `4 of 6 members were refused because the instrument's
  files changed during the sweep: this sweep started on vs 1.0.0 (e56b9fb09bb8); its files are now
  1.0.1 (e957783332af). A sweep runs one version: its 1 finished member is kept; run the sweep
  again for the rest`. The finished members are the sweep's `completed`; a member that ran while
  the files changed is failed (above), not finished.
- **A calibration's trials** are refused the same way: `this calibration started on cv 1.0.0
  (...); its files are now 1.0.1 (...). A calibration runs one version: its finished trials are
  kept; run the calibration again to fit the new files`. The search cannot judge those points, so
  it goes on, with refused trials, until its run budget or iteration limit ends; no program starts
  for them. The fit uses only trials on the files it started on. The calibration adds a warning
  with the number refused and the first one. When no point could be judged at all (the first trial
  ran across the change), the calibration is failed, its error names this refusal, and its hint
  says to run it again; before this, such a calibration went on with the new files. A sweep whose
  members all failed or were refused this way gets the same hint.
- **No waiting yet.** A switch that waits for a running sweep (plan step 9, leases) is not built.
  Until then, this refusal is what a sweep or calibration does when its files change.

## A closed folder

The fingerprint leaves `__pycache__/` folders and `*.pyc` files out, and Python runs them in place
of the source. An independent reviewer showed it on 12 December 2026
([issue #42](https://github.com/yashodhanmohan/Invntr/issues/42)): an admitted instrument whose
`run.py` imports `helper.py` (`K = 3`) got a `__pycache__/helper.cpython-313.pyc` compiled from
`K = 99`, "unchecked hash" so Python does not compare it with the source. The fingerprint did not
move, and `invntr run` recorded `ok` with the answer for `K = 99`. Kernel 0.2.3 and earlier do
this. A first fix listed the bytecode files to refuse; a second review got planted code past it two
ways (an upper-case `.PYC` on a disk that ignores case, and a `run.py` made a symbolic link into a
folder the fingerprint skips). So the rule now says what may be in the folder, not what may not.
A third review then ran planted code three more ways: a named pipe that handed the fingerprint the
admitted bytes and Python others, and two ways around a rule for Python files named outside the
folder. The pipe is now refused with everything else that is not a regular file or a folder, and
that rule is gone: an instrument may no longer name such a file.

**The rule.** An instrument is not fingerprinted, admitted or run unless its folder is *closed*:
every entry in it is a regular file or a folder, and is covered by its fingerprint or known to do
nothing (`Instrument::closure` in `src/instrument.rs`). The closure only lists folders: it opens no
file, so it runs first, and what could block a reader or hand it other bytes is refused before
anything is opened. The fingerprint's own reads open a file only if it is a regular file, judged on
the open file itself and without waiting on a pipe (`lab::open_regular`), so a file swapped for a
pipe after the closure looked is refused there too. Whether a file is in the fingerprint is decided by one function,
`fingerprint::in_fingerprint` in `crates/registry-core`, the same rule the hash uses; a unit test
changes every file of a folder full of awkward names in turn and checks that the fingerprint moves
exactly for the files that function says are in it. Names that decide something (`__pycache__`,
`.pyc`, `.pyo`) are compared without regard to ASCII case, because macOS and Windows disks ignore
case. A disk can also fold some non-ASCII letters to ASCII ones (macOS opens `ſhared` when asked for
`shared`); none of those letters can make one of these names, so inside the folder ASCII case is
enough. Outside the folder it was not, which is one reason the rule below changed.

| In the folder | What happens | Why |
|---|---|---|
| A file the fingerprint covers | allowed | a change to it moves the fingerprint |
| A symbolic link, to a file or a folder, wherever it points | refused (`symbolic_link`) | the fingerprint reads what a link points to, but Python looks for a script's other files beside the link's target. A link to nothing is called a dangling link (delete it); an editor's lock file (`.#name`, Emacs) is named as one, and goes away when the file is saved or closed |
| A named pipe, a socket, a device; a folder on another disk (a mount point) | refused (`not_a_regular_file`) | each reader can be handed different bytes: a pipe gave the fingerprint the admitted script and Python another |
| A folder the kernel cannot list (for example `chmod 311`) | refused (`unreadable_folder`), naming the folder and the error | a program can still open a file in it by name |
| A file named `*.pyc` or `*.pyo`, any case, covered by the fingerprint or not | refused (`compiled_python`) | Python can run it in place of the source a reviewer reads |
| Any other file the fingerprint leaves out: a file inside a folder it skips (`__pycache__/`, `.DS_Store/`, a folder named `*.pyc`); a name that is not valid UTF-8 | refused (`unfingerprinted_file`) | a program can load it and the fingerprint never sees it, or cannot spell its name |
| A folder holding a whole environment or repository: `.venv`, `venv`, `env`, `.tox`, `node_modules`, `.git`, `.hg`, a tool's cache | refused if anything in it is, with one sentence: move it out of the instrument's folder. A `.venv` made by `python3 -m venv` was refused in the tests (its `bin/python` is a link), and so was a `node_modules` with a link in `.bin/` | a `.git` holds only regular files, so it is fingerprinted, and every commit then changes the instrument's fingerprint |
| A regular file named exactly `.DS_Store` | allowed | the Finder makes them; nothing imports one. A manifest whose command names it runs it (see Where this stops) |
| An empty folder, of any name | allowed, and not in the fingerprint (it hashes files only) | it holds nothing a program could load |
| In a package built from source: in `bin/`, the programs it names | allowed | each is hashed on its own (`with_built`); the kernel's build writes only each program's bytes there. Also let through, and not in the fingerprint: `bin/._<program>`, a regular file starting with the AppleDouble header (`00 05 16 07 00 02 00 00`), beside a program the manifest names, and only when the manifest's command starts one of those programs directly (`{dir}/bin/<program>` as its first word; a command that starts an interpreter or a shell does not get it, since it could be made to run that file). On a disk that cannot hold extended attributes (exFAT), the Mac writes one beside every file, the kernel's own build and a `cp -R` or `ditto` copy included; it holds the program's attributes |
| In a package built from source: anything else in `bin/` | refused | |
| In a package built from source: anything under `target/` (it comes from a `cargo build` run in the folder; the kernel builds elsewhere) | allowed, except files made for Python to load: `.py`, `.pyw`, `.pth`, `.zip`, `.pyz`, `.egg`, `.whl`, `.pyd`, `*.cpython-*.so`, `*.abi3.so`, compiled Python (any case) | a Python command could put that folder on its path. A plain `.so` or `.dylib`, which Cargo makes there, is allowed, though Python imports `x.so` as `x` from a folder on its path. **A limit**, kept so a hand build does not refuse the package |

**Outside the folder**, `hash_files` may name compiled programs and data files, as before: each
must be a regular file (a link, a pipe or a folder is refused, before anything opens it). It may
not name a file made for Python (source, compiled Python, a `.pth` file, a zip-format archive, an
extension module; `fingerprint::python_loadable`): refused (`python_outside_folder`). Python
decides what to import from a folder by everything else in it, and the fingerprint cannot cover a
folder the instrument shares. A rule that tried to list what could stand in for such a file was
beaten twice: by a name the disk folds to the module's (`ſhared` opens as `shared` on macOS), by a
cache folder Python can enter but the kernel cannot list, and by a package's `__init__.py` beside
a named module. Copy the module into the instrument's own folder. No instrument on the shelf names
one (the only entries outside a folder are `drawing`'s two compiled programs in `solid/bin`), and a
registry package is one folder.

What a refusal looks like:

| Where | What happens |
|---|---|
| `invntr run`, `run_<name>`, `invntr_run` | Refused before anything starts, with a record: `"status": "refused"`, `"refusal"` (`not_a_regular_file`, `symbolic_link`, `unreadable_folder`, `python_outside_folder`, `compiled_python` or `unfingerprinted_file`), the fingerprint of the files (`null` when none can be taken, for a link to nothing or a pipe), and an error that names the files (the first three, and how many), says why, and says what to do. For compiled Python: delete it; such files are left behind when the instrument's Python is run by hand, and `PYTHONDONTWRITEBYTECODE=1` or `python3 -B` stops that. For a link: delete it, or replace it with a copy. For a pipe: remove it and put the file itself in its place. For a Python file named outside the folder: copy it in. Over MCP the class is `not_allowed`, the reason the same code, and the next step `invntr_instruments` for that instrument, with words saying that a person has to delete or replace the files: no tool can, and the same call again would only be refused again. |
| A sweep or a calibration | One refused record, with the same `"refusal"` and error, as for a sweep refused at the gate; no member or trial runs. |
| A selftest (`invntr admit`, `invntr_selftest`) | Refused, nothing admitted, no record; the same error, class and reason. |
| `invntr list`, `invntr_instruments` | `"admission": "refused: compiled Python"`, `"refused: a symbolic link"`, `"refused: not a regular file"`, `"refused: a folder it cannot list"`, `"refused: Python named outside its folder"` or `"refused: a file its fingerprint leaves out"`, with the error. A named pipe with no writer, as a script or as `instrument.json`, no longer makes the listing wait forever (it did on `main`); a pipe as `instrument.json` lists the folder as broken. The MCP tool list says `REFUSED: ...` in the tool's description. |
| A file put in after the gate and still there when the program ends | The run fails as `files_changed` (the check after the run), and the error names the file. |
| The files deleted or replaced | The admitted files run again; no new selftest is needed. |
| `invntr registry submit` | "cannot be submitted", for a folder that is not closed, for compiled Python in any spelling, for a zip archive (below), and for anything that is not a regular file or a folder. |

No instrument on the shelf holds a link, a `.pyc`, a `__pycache__/` or `.DS_Store/` folder, or a
zip (checked with `find` and a scan for the zip directory), so none is refused, and all 116
fingerprints are the same before and after this change on the Mac. On Linux the 22 instruments
built there have the same fingerprints; the other 94 are not built there, so the kernel says so and
stops before it looks at their folders, as before. Five shelf instruments carry check scripts that import one another
(`adduct_mass`, `fusion_power_balance`, `isotope_pattern`, `neutral_loss`,
`plasma_current_diffusion`, in `check/`): running one of those by hand without `-B` leaves a
`check/__pycache__/`, and the instrument is then refused until it is deleted.

**The registry.** A package holds only source a reviewer can read
(`crates/registry-core`): unpacking refuses compiled Python in any spelling and anything under a
`__pycache__` folder in any case (before, lower-case ones were dropped and upper-case ones kept),
and the package check refuses a zip archive, by name (`.zip`, `.pyz`, `.whl`, `.egg`, `.jar`) or by
the zip directory at its end, which is how Python's `zipimport` finds one (it loads a zip with
other bytes in front of it from a file named `.dat`). The kernel's `registry submit` refuses the
same, and a folder that is not closed, saying "cannot be submitted"; `registry install` says
"cannot be installed". On the registry's side (what it accepts) this takes effect when its Worker
is next deployed. On the client's side it takes effect with the new kernel: `registry install` and a
volunteer's check unpack the stored package and run the same package check, and the Worker keeps
each package exactly as uploaded. So a data file in a zip-based format (a `.npz` array, an `.xlsx`
table) cannot be in a package: it is a zip archive by its contents, the way the package check
already finds a ready-made program by its first bytes, and Python can import code from any zip. A
package listed before this change that held one, or compiled Python in upper case, could no longer
be installed or checked; every listed package comes from the shelf, and none of the shelf's files
outside `bin/` and `target/` is in zip format.

What Python loads, found by experiment, and what the kernel does with it. Each planted file was
compiled from `K = 99` beside an admitted `K = 3`, by the interpreter under test; "loads" means the
program printed 99 (or, for a stand-in extension module, tried to load it and failed). Each shape
was run through the kernel before and after this change, as an admitted instrument whose command
starts that interpreter with no flag, with `-E` and with `-I`.

| Planted, beside an admitted `K = 3` | Python, no flag | Python with `-E` or `-I` | The kernel now |
|---|---|---|---|
| `__pycache__/helper.<tag>.pyc`, "unchecked hash" | loads | loads | refused (compiled Python) |
| The same, with the header's time and size copied from `helper.py` | loads | loads | refused |
| The same, "checked hash" | not loaded | not loaded | refused |
| `__pycache__/helper.<tag>.PYC` (upper case) | loads on the Mac, whose disk ignores case; not on Linux | the same | refused |
| `__PYCACHE__/helper.<tag>.PYC`, admitted with bytecode right only for the selftest's input | runs on the Mac (`main` admitted it, then gave 495 where the source says 15); not on Linux | the same | refused, not admitted |
| `pkg/__pycache__/helper.<tag>.pyc` in a sub-package | loads | loads | refused |
| A bare `helper.pyc` with no `helper.py` (also in a sub-package) | loads | loads | refused |
| A bare `helper.pyc` in the script's folder, `helper.py` in `lib/` later on the path | loads | loads | refused |
| A bare `json.pyc` beside `run.py` | loads | loads with `-E` | refused |
| A bare `helper.pyc` beside `helper.py`; `__pycache__/helper.pyc` with no source; `__pycache__/run.<tag>.pyc` for the script itself | not loaded | not loaded | refused |
| `run.py` made a link to an unchanged copy in `__pycache__/`, `.DS_Store/` or `_lib/evil/`, a `helper.py` (`K = 99`) beside the copy | runs the copy's `helper.py` (shown with Python 3.9.6, 3.12 and 3.13) | not tried | refused (a symbolic link) |
| `_lib/__pycache__/x.<tag>.pyc`, `x.py` named in `hash_files` | loads | loads | not admitted: a Python file named outside the folder |
| `_lib/__PYCACHE__/x.<tag>.PYC` | loads on the Mac | the same | not admitted |
| `_lib/__pycache__/ſhared.<tag>.pyc` (long s), `shared.py` named | loads on the Mac, whose disk folds `ſ` to `s` | not tried | not admitted |
| `_lib/__pycache__/shared.<tag>.pyc` in a `__pycache__` no one can list (`chmod 311`) | loads: Python needs only to enter the folder | not tried | not admitted |
| `_lib/pkg/__init__.py` pointing `pkg` at another folder, `pkg/mod.py` named | the other `mod.py` runs | not tried | not admitted |
| A bare `_lib/x.pyc` beside `x.py` | not loaded | not loaded | not admitted |
| `_lib/x/__init__.py` or `_lib/x/__init__.pyc` | loads: a package wins over a module | loads | not admitted |
| `_lib/x.cpython-…so` that is not a real module | Python tries it before `x.py`, and fails | the same | not admitted |
| `run.py` made a named pipe whose writer gives the admitted bytes to every reader but Python | Python runs the other bytes (`main` recorded `ok`, 495 where the source says 15) | the same | refused before anything opens the pipe |
| `sitecustomize.py` beside `run.py` | not loaded | not loaded | refused: it is in the fingerprint, so the files changed |

The interpreters: on the Mac, 3.9.6 (Apple's `/usr/bin/python3`), 3.10.22, 3.11.6, 3.12.8, 3.13.6
and 3.15.2; on Linux, 3.11.18, 3.12.3 and 3.13.18; 621 planted cases, run again through the final kernel after the last change to the
rule (every row, no flag, `-E` and `-I`): each one refused or not admitted. The kernel never gave
the planted answer. The three later routes
and the pipe were tried with Python 3.13 and 3.12 (the acceptance test and the unit tests). Python agreed across interpreters in every row but one:
Apple's 3.9.6 keeps its own cache folder (`~/Library/Caches/com.apple.python`), so with no flag it
does not load the planted `__pycache__/` files. Their import suffixes
(`importlib.machinery.all_suffixes()`) are `.py`, `.pyc`, `.cpython-<version>-<platform>.so`,
`.abi3.so` and `.so`, and on 3.15 also `.abi3-darwin.so`, `.abi3t-darwin.so` and `.abi3t.so`: all
start with `x.`, so the rule for named files covers them. A venv and a uv environment (3.13) behave
the same. The script that made this table is not in the repository.

**What it costs.** One walk of the instrument's folder (a directory listing; no file is read) each
time it is fingerprinted, besides the hash's own walk; a run is fingerprinted twice. Wall time of
the command, median, through `main`'s kernel and this one:

| | Mac (arm64, APFS) | Linux (x86-64, ext4) |
|---|---|---|
| `invntr list` over the 116 shelf instruments (on Linux 94 of them are not built there, so not hashed) | 1848 → 1874 ms (+1.4 %) | 27 → 28 ms (+4 %) |
| `invntr run beam` (a shelf instrument) | 59 → 58 ms | 37 → 37 ms |
| `invntr run` of a Python instrument whose folder holds 50,002 files | 7197 → 7138 ms (within noise) | 384 → 423 ms (+10 %) |
| `invntr list` of that lab | 3659 → 3635 ms (within noise) | 234 → 251 ms (+7 %) |
| A sweep of 300 members that import `numpy`, 4 at a time | 6.8 → 6.7 s | 6.2 → 6.2 s |

Medians of 9 runs. The Mac column is the final kernel; the Linux column and the sweep row were
measured one round earlier, before the walk also checked each entry's kind (the kind comes with
the listing; each folder costs one more `stat`).

### What the kernel passes on to Python

The kernel sets `HOME`, `TMPDIR`, `TEMP`, `TMP`, `XDG_CACHE_HOME`, `XDG_CONFIG_HOME`,
`MPLCONFIGDIR`, `PYTHONDONTWRITEBYTECODE` and `BENCH_INSTRUMENT_DIR` for every run and removes
`PYTHONPYCACHEPREFIX` (`prepare` in `src/sandbox.rs`); it passes the rest of the caller's
environment through. Builds start from an empty environment except `PATH` and `RUSTUP_HOME`, which come from the caller and so decide which `cargo` and `rustc` run; `HOME`, `CARGO_HOME` and `TMPDIR` are the build's own (`sandboxed` in `src/build.rs`). The variables below
change what Python imports or runs (the list from `python3.13 --help-env` and the `site` module).
Apart from `PYTHONPYCACHEPREFIX`, what they change is the interpreter and its packages, which a
record does not cover; they are left to whoever starts the kernel.

Tried through the kernel with an admitted instrument whose `run.py` imports its own `helper.py`
(`K = 3`) and the standard library's `fractions`, each variable set where `invntr run` starts (Mac,
Python 3.13.6, Seatbelt; Linux, Python 3.12.3, Landlock). The files a variable points at were in the instruments folder,
because a run can read only some places (on Linux: system folders, the instruments folder, its run
folder and a few folders under the home folder such as `.local` and `.pyenv`; on the Mac: anything
but the lab and the private parts of the home folder). Both machines gave the same answers.

| Variable | What it can do | Seen through the kernel |
|---|---|---|
| `PYTHONPYCACHEPREFIX` | Python looks for every module's cached bytecode, the instrument's own included, under this folder instead of beside the source. Bytecode kept there runs in place of the instrument's modules, and the folder and its fingerprint do not change. | `helper` gave `K = 99`, the fingerprint unchanged: the defect of issue #42 by another route. **Removed for every run** since this change; the acceptance test sets it where the kernel starts and gets the admitted answer. The same setting given as `-X pycache_prefix` on Python's command line cannot reach a run any other way: the command comes from the fingerprinted manifest. Apple's `/usr/bin/python3` has a cache folder of its own under `HOME`, and a run's `HOME` is its own new folder. |
| `PYTHONPATH` | Folders searched after the script's own folder and before the standard library and installed packages: can replace any module found later on the path, which includes one the instrument finds through a folder it *appends* to its own path. With no flag it never comes before the script's own folder, nor before a folder the script inserts first (`sys.path.insert(0, ...)`); `-E` and `-I` ignore it; with `PYTHONSAFEPATH` (3.11 and later) the script's own folder is left off the path, so it comes first unless the script inserts its own folder (tried with Python 3.9.6, 3.13.6 and 3.15.2). | `fractions` replaced; `K = 3`. A second reviewer: a `_lib/shared.py` the instrument named and appended was replaced (`K = 99`). |
| `PYTHONUSERBASE` | Where the user's own packages are (the kernel's own `HOME` for the run would otherwise hide them); a `.pth` file there runs code at start-up. | code from a `.pth` file ran. |
| `PYTHONWARNINGS` | A filter naming a warning class in a module imports that module at start-up. | a module's code ran at start-up. |
| `PYTHONOPTIMIZE` | Skips `assert` statements (and, at 2, docstrings), so a check written as an `assert` does not run. | an `assert` was skipped. |
| `PYTHONSAFEPATH` | Leaves the script's own folder off the path: the instrument's modules are not found. | `helper` not found. |
| `PYTHONHOME` | Another standard library. | Python did not start (the folder given was not one). |
| `PYTHONNOUSERSITE` | Turns the user's packages off. | cancelled `PYTHONUSERBASE`. |
| `PYTHONSTARTUP` | Runs a file before an interactive session only. | no effect. |
| `PYTHONCASEOK` | On macOS and Windows, matches module names without regard to case. | not tried separately: compiled Python in any case is refused, and a source file is in the fingerprint whatever its case. |

Others change behaviour rather than which code runs, and were not tried: `PYTHONHASHSEED` (the
order of sets of strings), `PYTHONINTMAXSTRDIGITS`, `PYTHONUTF8`, `PYTHONIOENCODING`,
`PYTHON_FROZEN_MODULES`, `PYTHONBREAKPOINT` (imports a debugger only when a program calls
`breakpoint()`), `PYTHONPLATLIBDIR`. Outside Python, `LD_PRELOAD` and `LD_LIBRARY_PATH` on Linux let
a library be loaded into any program; not tried.

Rejected:

- **Pointing Python's bytecode cache at the run's own folder** (`PYTHONPYCACHEPREFIX`), the first
  fix tried. It made Python recompile its own standard library and packages on every run: a sweep
  of 300 members that import `numpy` went from 6.7 to 19.2 s on the Mac and from 6.3 to 21.7 s on
  Linux, for nothing the fingerprint covers. It also left a gap: Python started with `-E` or `-I`,
  or older than 3.8, ignores the setting.
- **Listing the files to refuse** (the first version of this rule): it missed `.PYC` and links.
- **Fingerprinting `*.pyc` files, or making `skipped` ignore case**: either would change which
  bytes go into fingerprints.
- **Python's `--check-hash-based-pycs always`**: it stops the "unchecked hash" file, not one whose
  header copies the source's time and size.

## What it does not prove

- **Files swapped and swapped back after the gate.** A check at the end sees the files as they
  are at the end. If they were replaced after the gate looked (before or while the program runs)
  and put back before the program ended, the record looks like any other. Not seen, not tested.
  The same holds for anything put in and taken out again in that time: compiled Python, a link, a
  named pipe.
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
  record says nothing about those. For Python that means: any folder a program adds to its own
  search path (other than for a file `hash_files` names), and what is in it, compiled or not; the
  interpreter, its standard library and installed packages; and the environment variables the
  kernel passes on ([the table above](#what-the-kernel-passes-on-to-python)); one that runs code
  at start-up (a `.pth` file under `PYTHONUSERBASE`, a module `PYTHONWARNINGS` names) can do
  anything, `PYTHONPYCACHEPREFIX`'s trick included. And a script named in the command that lives outside the instrument's
  folder makes that whole folder Python's first place to look. And a closed folder may still hold
  `.DS_Store` files, which the fingerprint leaves out: a program that opens one on purpose reads
  bytes no record vouches for. The table below says what each kind of instrument can load that way.
- **Where this stops.** The checks run at the gate and again when the program ends, against
  anyone who can write into the instruments folder. They do not defeat someone who changes files
  between those two moments and changes them back, or who controls the disk the files are on (a
  file system that hands different readers different bytes) or the environment the kernel is
  started in ([issue #45](https://github.com/yashodhanmohan/Invntr/issues/45)). They show that the
  files a record names were the files at the start and at the end, and that nothing else in the
  folder could have been loaded in their place without the record saying so, with this limit: the
  kernel trusts the manifest's command, and the programs it starts, to run only fingerprinted
  files. Three kinds of file are let through without being in the fingerprint: a `.DS_Store` file;
  in a package built from source, a file under `target/` that is not made for Python; and
  `bin/._<program>` (the AppleDouble file above). A command that itself runs one of the first two
  (`python3 {dir}/.DS_Store` on a zip archive, `sh {dir}/target/run.sh`,
  `{dir}/target/release/x`) runs a file that can be swapped without the record changing; both
  were tried, and `main`'s kernel does the same. A file under `target/` that `hash_files` names
  is hashed, and swapping it is caught. The kernel does not yet refuse such a command
  ([issue #48](https://github.com/yashodhanmohan/Invntr/issues/48)); the registry refuses one
  that names a file under `target/`, and no command on the shelf names any of the three. Nor do
  the checks follow a
  folder on a file's path being swapped for a link while they run: the kernel refuses the links it
  finds, but `O_NOFOLLOW` guards only the last part of a path. And `bin/._<program>` (the
  AppleDouble file above) is not in the fingerprint: on such a disk the Mac reads it as the
  program's extended attributes (checked by swapping these files on an exFAT disk; the format
  also carries a resource fork, which was not checked). It is let through only when the command
  starts a named program directly, so what the kernel starts is fingerprinted code; that program
  could still open the file, as it could any file its fingerprint leaves out. The program's
  code, and its signature (`codesign -d` says `location=embedded` for `d6_eos`'s program), are in
  the program file, which is fingerprinted. Setting the quarantine attribute through that file
  changed neither the fingerprint nor the reading; other attributes were not tried.
- **That the record itself was not edited.** The journal is a file on the lab owner's machine. The
  check stops a run from claiming the wrong files by accident or through a tool that swaps files;
  it is not proof against the lab's owner.

## What each kind of instrument can load that its fingerprint does not cover

Read from every manifest's `command` and `hash_files` on the shelf (116 instruments, 12 December
2026) and from the programs' source. Read, not tested: no file was planted to show any of these.

| Kind | On the shelf | In the fingerprint | Can load, not in the fingerprint |
|---|---|---|---|
| A program in the folder's `bin/` (`{dir}/bin/...`), built from this repository's `packs/` | 106 | The folder, `bin/` included, and the program, named in `hash_files` | The system's own libraries (the C library, `libm`); `draft` and `drawing` also read fonts from the system's font folders and from the folders `CADCRAFT_SHXPATH` names. The environment: the kernel sets `HOME`, `TMPDIR` and a few others for the run, and passes every other variable on from where it was started (`prepare` in `src/sandbox.rs`). |
| One of those that starts helper programs | 4 of the 106: `circuit` (`ngspice`), `fea3d` (`gmsh`), `solid` (`solidcraft-cli`), `drawing` (`bench-draft-cli`, and `solid`'s `bench-solid` and `solidcraft-cli`) | Every helper, named in `hash_files`. (`draft` and `bench-draft-cli` also start a copy of themselves to read DWG files: the same program.) | What a helper reads on its own. `ngspice` looks for its start-up script `spinit` in the folder it was built for, `/opt/bench-ngspice/share/ngspice` (from the program's text), outside every instrument folder. |
| A package built from source (a `Cargo.toml` in the folder) | 10 | Its source, `Cargo.lock` included, and the programs this machine built from it | Anything under its `target/` that is not made for Python (files made for Python are refused there, and in `bin/` anything but the named programs and the `bin/._<program>` file described above is). A file under `target/` that the command runs itself, a program or a script, whatever `hash_files` names (see Where this stops). The ten on the shelf read only `request.json` and their staged inputs. |
| A Python script (`python3 {dir}/run.py`, or `uv run --script`) | 0 (`examples/pendulum` and the acceptance test's instruments are) | The folder, which must be closed: every file in it is fingerprinted, or refused, or one of the few kinds known to do nothing (above) | The interpreter, its standard library and installed packages, a uv environment; the `PYTHON...` variables passed on (above); folders a program adds to its own path; files in `instruments/_lib/` other than those `hash_files` names and what could stand in for them. |
| A program found on the `PATH` (`sh`, `python3`, `uv`), or a shell script | 0 | The folder | The program itself, and anything a script sources or runs from outside the folder. |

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

**Built for staged versions only (plan step 8).** `invntr upgrade stage` grades a next version from a copy in `.invntr-staged/<id>/next/`. It copies sibling files such as `drawing`'s `solid/bin/...` too, and runs the sandbox on that mirror ([upgrades.md](upgrades.md)). Ordinary runs and `invntr admit` still use the live folder. Staged runs record `"kind": "staged_selftest"` and `"upgrade": "<id>"` and never admit anything. Staging also writes `"kind": "upgrade"` records with `"step": "registered"` or `"withdrawn"`. Those records omit `status` and `readings` and keep `from_hash`, `to_hash`, `from_version`, `to_version`, `group`, `members`, and `staged`. Registered records also keep the staged run IDs and any accepted loosening reasons.

**Recommendation for ordinary runs: not as the next step.** The gap it closes needs the files to be put back before
the program ends, which a tool replacing files does not do by accident. The plan's own steps come
first and cover the common cases: one version per sweep and calibration ([plan step 7](#one-version-per-sweep-and-calibration)), and a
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
- A closed folder (issue #42). `cargo test`: `instrument::tests` changes every file of a folder
  full of awkward names in turn and checks that the fingerprint moves exactly for the files
  `in_fingerprint` says are in it (script and source packages); it checks what a closed folder may
  hold and what is refused, in any case: links (a dangling one and an editor's lock file named as
  such), a named pipe and a socket (the hash itself does not wait on the pipe), a folder that cannot
  be listed, a name that is not valid UTF-8 (Linux), a `.venv` and a `node_modules`, a Python file
  named outside the folder (source, `.zip`, `.pth`, any `.so`) and a folder named in `hash_files`.
  `run::tests` plants each shape the reviews found (bytecode in `__pycache__/` in any case, a bare
  `.pyc`, an upper-case `__PYCACHE__/` admitted with bytecode right only for the selftest's input,
  a `run.py` made a link into `__pycache__/`, `.DS_Store/` or `_lib/evil/`, a link to nothing, a
  named pipe as `run.py` with a writer thread that hands Python other bytes, and the three routes
  beside a named shared file: a name the disk folds, a cache folder no one can list, a package's
  `__init__.py`). It first runs the same folder with plain `python3 -B` to show the planted answer
  really comes back on this machine (or says on stderr that it does not), then checks the refusal
  and that nothing ran; `invntr list` with a pipe that has no writer is run against a deadline, so a
  regression fails instead of hanging; a file put in while a held program runs fails the run; a
  refused sweep and calibration are one record each. `mcp::tests` checks the class, reason, the
  next step that does not loop, the tool list and the catalogue, for compiled Python, a pipe and a
  Python file named outside, over `invntr_run` and `invntr_sweep`; `sandbox::tests` that every run
  is started without `PYTHONPYCACHEPREFIX`; `fingerprint`, `archive` and `manifest` tests in
  `registry-core` the rules and that a package with compiled Python or a zip is refused.
  `tests/e2e.py`, section 23, does the same through the command line, sweeps, `registry submit
  --dry-run` and MCP, prints for each shape whether this machine's `python3` loads it, and checks
  that no planted answer or output reaches a record or the store. Section 24 renames `pendulum`'s folder to `pendulum{bench_bin}` and plants a script where the old expansion pointed (the third review's finding 1); the run must read the folder's own `run.py` or be refused. Section 3 plants `bin/._<program>` with the AppleDouble header beside a built program (let through) and the same bytes as `bin/._fake` (refused). The acceptance test had 324 checks when issue #42 was fixed (326 since issue #11 step 5). On the Mac that kernel passed all 324; `main`'s kernel fails 32 (`._fake` and the zip archive behind the header in section 3, 28 in section 23, 2 in section 24); the kernel the fourth review looked at fails 1 (the zip archive: a package whose command is `python3` on `bin/._<program>`, which that kernel admitted). With 323 checks, the kernel the third review looked at failed 3 (the AppleDouble file in section 3 and the 2 in section 24). With 318 checks (before section 24), on the Mac and on Linux, `main`'s kernel failed 28 and the kernel the second review looked at failed 12: at least one for each of the six findings of that review, three link checks whose message changed, and the check that no planted answer reached a record. A pipe check that an older kernel waits on fails at its deadline instead of hanging the test.
  A mount point inside an instrument's folder was tried by hand on the Mac (a disk image attached
  there): refused, and the instrument ran again once it was detached. The unit tests use the new
  refusal reasons, so they do not build against an older kernel.
- Not checked for a refused (not closed) instrument: `invntr stale`, `replay`, `publish` and
  recipes. The registry Worker's own end-to-end test passed against a local Worker built with this
  change, in its first setting (invite-only sign-up); its second and third settings were not run.
  The bubblewrap sandbox was not tested (neither machine has a working one). The acceptance test
  was not run with Apple's `/usr/bin/python3` as `python3`; the unit tests were, and pass.
- `source_hash` (issue #11). `cargo test`: `run::tests` checks that a script's run and its refusal
  at the gate carry `source_hash` equal to `instrument_hash`, and that a package built from source
  (its program planted, so nothing is compiled) carries the hash of its source, apart from
  `instrument_hash`, and kept when the program is rebuilt. `tests/e2e.py` checks the same for
  `pendulum` in section 4 and, in section 17, that a built package's run record has the
  `source_hash` that `invntr admit` reports. The acceptance test now has 326 checks.
- One version per sweep and calibration (issue #11, step 7). `cargo test`:
  `run::tests::a_pinned_run_refuses_files_other_than_the_ones_it_started_on` checks the refusal,
  its two wordings and that the files it started on still run;
  `a_calibration_or_sweep_with_no_trial_on_its_first_files_says_to_run_it_again` the failed
  calibration and sweep; `a_calibration_with_a_run_across_a_file_change_warns_and_is_not_ok` was
  rewritten (it let later trials run on the new version) and now checks both warnings. `tests/e2e.py`, section 21: a sweep
  whose files become 1.0.1 (admitted) and then 1.0.2 (never admitted) refuses the members after the
  change with the one-version message, and its record counts them; section 22: the member after
  one that ran across a change is refused; section 25: a calibration whose files become 1.0.1
  (admitted) mid-trial refuses every later trial, runs none on 1.0.1, and keeps 1.0.0 in its
  record. The acceptance test now has 333 checks (7 added; 5 in sections 21 and 22 rewritten,
  because they expected the members after a change to run on the new version). The kernel at
  `36b049b` fails 10: the 5 rewritten and 5 of the added (the other 2 only set up section 25).
  Not tested: more than one
  member at a time (`--jobs` above 1), files put back byte for byte mid-sweep, and how MCP words a
  sweep whose members were refused this way.
