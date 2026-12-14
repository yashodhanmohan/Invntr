# What a run record's fingerprint proves

New in `0.2.4`. Kernel `0.2.3` and earlier did not check the files again after a run. An `ok` record from `0.2.3` or earlier proves only "the gate saw these files before the program started". This page answers [issue #38](https://github.com/yashodhanmohan/Invntr/issues/38).

## The fingerprint in a record

Every run record has `instrument_hash`, one SHA-256 over the instrument's files. It covers the instrument folder, every program in `hash_files`, and any built source binary. External `hash_files` entries include programs like `drawing`'s `{dir}/../solid/bin/bench-solid`. The kernel reads `version` from those same `instrument.json` bytes at that moment.

Every run record also holds `source_hash` from the same file read. For a script, it equals `instrument_hash`. For a source package, it is the source hash without locally built binaries. That matches the `source_hash` that `invntr admit` reports and the registry signs. A rebuilt binary changes `instrument_hash` but leaves `source_hash` unchanged.

For a compiled pack outside a source package, `source_hash` equals `instrument_hash` and differs across machines. A refused record carries both hashes, or `null` when fingerprinting fails. Older records lack `source_hash`. Sweep and calibration summary records do not carry it yet; only their member runs do.

Inside a folder, the fingerprint skips `__pycache__/`, `*.pyc`, and `.DS_Store`. For source packages, it skips `bin/` and `target/` except named package binaries (`crates/registry-core/src/fingerprint.rs`). Python loads bytecode instead of source, so the kernel refuses skipped files inside the folder. See [A closed folder](#a-closed-folder) (issue #42).

## What it proves

For a record with `"status": "ok"` written by kernel `0.2.4` or later:

1. **Before the program started**, the files matched this fingerprint and passed the admission gate (`invntr admit`). A selftest run is the one exception because it runs un-gated to admit files.
2. **After the program ended**, the files matched the same fingerprint again. The kernel computes it with the same function before reading `result.json` or any output file.

Thus, every reading in an `ok` record came from files that stayed admitted from start to finish.

## When the files change during a run

If the post-run fingerprint differs from the gate fingerprint, the run is marked **failed**:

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

- **Kept:** pre-run `instrument_hash` and `version`, post-run `instrument_hash_after` and `version_after`, and the `log`. Both post-run fields are `null` if fingerprinting fails (for example, a deleted file), with the reason in `error`.
- **Not kept:** no `values`, `files`, `output_hash`, or `stderr_tail`. Output files never enter the lab store. No reading or output can reach a sweep table, study, report, or published page.
- **The log stays readable**, like any failed run's log. Users can inspect it on request (`invntr file <run> log`, `invntr_file`, `invntr export`). Pages and reports omit logs, and blind reviews cannot read them.
- **This check runs first.** It overrides timeouts, crashes, and instrument refusals.
- **`error_source` is `"files_changed"`, never `"instrument"`.** An `expect_refusal` selftest passes only on the instrument's own refusal. A swapped-in program cannot pass by refusing with matching text ([known-answers.md](known-answers.md)).

Each lab component handles a `files_changed` failure like this:

| Where | What happens |
|---|---|
| `invntr run`, `run_<name>`, `invntr_run` | Run fails as shown above. MCP sets class `execution_error`, reason `files_changed`, and next step **the same call again**. Reply includes `error_source`, `instrument_hash`, and `instrument_hash_after`. |
| A sweep | Failed member increments `failed_by_status` and records its error without adding statistics. `table.csv` records its status and error with empty readings. Later members are refused ([below](#one-version-per-sweep-and-calibration)). |
| A calibration | Failed trial warns the search away from that point and adds a warning count. Calibration `ok` becomes `false`; run it again. Later trials are refused ([below](#one-version-per-sweep-and-calibration)). |
| A selftest (`invntr admit`, `invntr_selftest`) | Case fails, nothing is admitted, and any prior admission clears. Selftests also fail if files move between cases or after the last case (untested directly). Output returns `"admitted": false`, `"files_changed": true`, and MCP advises re-running selftest. `"admitted"` now accurately reflects register state. |
| A replay | Replay fails and reports `error_source`. The kernel skips comparisons. |
| A recipe step | Step fails with its error. Downstream steps needing its readings skip automatically. |

## One version per sweep and calibration

A sweep or calibration fingerprints its instrument once at its gate. It stores that identity in its record as `swept_instrument_hash` and `swept_version`, or `calibrated_instrument_hash` and `calibrated_version`.

Before each member or trial runs, the kernel checks live files against that pinned fingerprint. A changed folder is refused, even if admitted (issue #11, rule 10 of [planned upgrades](designs/planned-upgrades.md)). From acceptance test section 21:

```text
"status": "refused", "refusal": "other_version", "version": "1.0.1", "instrument_hash": "e957783332af...",
"error": "this sweep started on vs 1.0.0 (e56b9fb09bb8); its files are now 1.0.1 (e957783332af). A sweep runs one version: its finished members are kept; run the sweep again for the rest"
```

- **Before the gate.** Unadmitted mid-sweep edits now return this error instead of `vs changed since it passed its selftest`. Restoring the exact initial bytes lets remaining members pass.
- **Sweep warning.** The sweep appends: `4 of 6 members were refused because the instrument's files changed during the sweep: this sweep started on vs 1.0.0 (e56b9fb09bb8); its files are now 1.0.1 (e957783332af). A sweep runs one version: its 1 finished member is kept; run the sweep again for the rest`. Here "finished" means `completed`; a member running across the edit fails (above).
- **Calibration trials.** Refused trials report: `this calibration started on cv 1.0.0 (...); its files are now 1.0.1 (...). A calibration runs one version: its finished trials are kept; run the calibration again to fit the new files`. Refused trials start no subprocess and advance until the budget ends. The fit uses only initial-version trials and appends a warning. If zero trials run on the starting version, calibration fails with a rerun hint. A sweep where zero members complete gets the same hint.
- **No waiting yet.** Lease locks that wait for active sweeps (plan step 9) are not built yet. Until then, sweeps and calibrations refuse version changes mid-run.

## A closed folder

The fingerprint skips `__pycache__/` and `*.pyc`, which Python executes instead of source files. On 12 December 2026, an independent reviewer demonstrated this gap ([issue #42](https://github.com/yashodhanmohan/Invntr/issues/42)).

A planted `__pycache__/helper.cpython-313.pyc` compiled from `K = 99` used unchecked-hash headers beside `K = 3` source. Kernel `0.2.3` saw an unchanged hash and recorded `ok` with `K = 99`.

A first blocklist fix missed uppercase `.PYC` files and symlinks into skipped folders. A third review found named pipes serving different bytes per read, plus external Python path tricks. Therefore, the rule now specifies allowed folder contents instead of a blocklist, and forbids external Python paths.

**The rule.** Every instrument folder must be *closed* before fingerprinting, admission, or execution. Every entry must be a regular file or folder that is either fingerprinted or known inert (`Instrument::closure` in `src/instrument.rs`).

The closure pass lists directories without opening files first, blocking named pipes early. File reads verify regular file descriptors via `lab::open_regular` without following pipes. One shared predicate (`fingerprint::in_fingerprint` in `crates/registry-core`) governs both hashing and closure checks.

Unit tests mutate every tricky filename inside a test folder and verify exact hash changes. Decision names (`__pycache__`, `.pyc`, `.pyo`) use ASCII case-insensitive comparison. On case-folding macOS disks, no checked non-ASCII fold produces those names inside a folder. Outside the folder, case folding created bypasses, which helped motivate banning external Python files.

| In the folder | What happens | Why |
|---|---|---|
| Fingerprinted file | Allowed | File edits change the fingerprint. |
| Symbolic link (file or folder) | Refused (`symbolic_link`) | Hashing follows targets, whereas Python imports modules beside link targets. Delete dangling links; Emacs `.#name` locks clear on save. |
| Pipe, socket, device, or mount point | Refused (`not_a_regular_file`) | Readers can receive different byte streams. |
| Unreadable folder (e.g. `chmod 311`) | Refused (`unreadable_folder`), naming folder and error | Processes can still open files inside by name. |
| `*.pyc` or `*.pyo` (any case) | Refused (`compiled_python`) | Python can execute bytecode instead of audited source. |
| Other un-fingerprinted file (inside `__pycache__/`, `.DS_Store/`, `*.pyc/`, or non-UTF-8 name) | Refused (`unfingerprinted_file`) | Code can load it unseen by the fingerprint or path serializer. |
| Environment/repo folder (`.venv`, `venv`, `env`, `.tox`, `node_modules`, `.git`, `.hg`, cache) | Refused if non-empty, telling user to relocate it | `.venv` and `node_modules` contain links; `.git` commits drift hashes continuously. |
| Regular `.DS_Store` file | Allowed | Finder creates it and nothing imports it (commands running it are noted below). |
| Empty folder | Allowed, excluded from hash | Holds no loadable file. |
| Source package `bin/<named_program>` (plus AppleDouble `bin/._<program>`) | Allowed | Named binaries hash in `with_built`. AppleDouble headers (`00 05 16 07 00 02 00 00`) are allowed only when the command invokes `{dir}/bin/<program>` directly, never via shell or interpreter. exFAT disks emit AppleDouble files beside copied binaries. |
| Source package: other files in `bin/` | Refused | Only named binaries may ship in `bin/`. |
| Source package `target/` entries | Allowed except Python-loadable files (`.py`, `.pyw`, `.pth`, `.zip`, `.pyz`, `.egg`, `.whl`, `.pyd`, `*.cpython-*.so`, `*.abi3.so`, bytecode) | Guards against `cargo build` outputs breaking admission while blocking Python imports there. Plain `.so`/`.dylib` files remain a known trade-off so manual builds work. |

**Outside the folder**, `hash_files` accepts compiled programs and data files only. Every entry must be a regular file; links, pipes, and folders fail before opening. Python-loadable files (source, bytecode, `.pth`, zips, extensions via `fingerprint::python_loadable`) are refused (`python_outside_folder`).

Python resolves imports across external folders in ways a single-file hash cannot cover. Three independent bypasses broke external Python whitelists (case-folded names like `ſhared`, `chmod 311` caches, sibling `__init__.py`). Copy shared Python modules inside each instrument folder instead. Zero shelf instruments use external Python today (`drawing` only references compiled `solid/bin` binaries).

Refusal behavior across entrypoints:

| Where | What happens |
|---|---|
| `invntr run`, `run_<name>`, `invntr_run` | Refuses pre-run with `"status": "refused"`, `"refusal"` (`not_a_regular_file`, `symbolic_link`, `unreadable_folder`, `python_outside_folder`, `compiled_python`, `unfingerprinted_file`), current hash (or `null`), three sample paths, reason, and fix. MCP uses class `not_allowed`, advises human cleanup via `invntr_instruments`, and stops looping. |
| Sweep or calibration | Writes one refused record and starts zero members or trials. |
| Selftest (`invntr admit`, `invntr_selftest`) | Refuses, admits nothing, and writes no record. |
| `invntr list`, `invntr_instruments` | Reports `"admission": "refused: ..."` with the cause. Named pipes as scripts or `instrument.json` no longer hang listings. MCP tool descriptions prefix `REFUSED: ...`. |
| Unclosed file added mid-run | Post-run check fails as `files_changed` and names the file. |
| After cleanup | Original admitted files run without re-admitting. |
| `invntr registry submit` | Refuses unclosed folders, bytecode, zip archives, and non-regular entries. |

Zero shelf instruments hold links, `.pyc`, `__pycache__/`, `.DS_Store/`, or zip files. On macOS, all 116 hashes match prior builds. On Linux, all 22 built instruments match prior hashes, while the 94 unbuilt packs fail pre-hash checks cleanly as before.

Five shelf check scripts import peers (`adduct_mass`, `fusion_power_balance`, `isotope_pattern`, `neutral_loss`, `plasma_current_diffusion`). Running one manually without `-B` creates `check/__pycache__/`, causing refusal until deleted.

**The registry.** Unpacking (`crates/registry-core`) rejects any case-variant bytecode or `__pycache__/` paths and zip archives (`.zip`, `.pyz`, `.whl`, `.egg`, `.jar`, or trailing zip directory bytes). Kernel `registry submit` and `registry install` enforce identical checks, matching Worker validation once deployed.

Because zip-based formats (`.npz`, `.xlsx`) carry trailing zip directories that Python `zipimport` loads, registry packages forbid them. None of the shelf source files outside `bin/` and `target/` are zip files.

Experimental Python bytecode test matrix (planted `K = 99` beside `K = 3`, run without flags, `-E`, and `-I`):

| Planted beside admitted `K = 3` | Python, no flag | Python with `-E` or `-I` | Kernel now |
|---|---|---|---|
| `__pycache__/helper.<tag>.pyc`, unchecked hash | Loads | Loads | Refused (compiled Python) |
| Same with source mtime/size header | Loads | Loads | Refused |
| Same, checked hash | Not loaded | Not loaded | Refused |
| `__pycache__/helper.<tag>.PYC` (uppercase) | Loads on macOS | Same | Refused |
| `__PYCACHE__/helper.<tag>.PYC` passing selftest only | Ran wrong answer on macOS earlier | Same | Refused, not admitted |
| `pkg/__pycache__/helper.<tag>.pyc` in sub-package | Loads | Loads | Refused |
| Bare `helper.pyc` without `helper.py` | Loads | Loads | Refused |
| Bare `helper.pyc` beside source later on path | Loads | Loads | Refused |
| Bare `json.pyc` beside `run.py` | Loads | Loads with `-E` | Refused |
| Bare `helper.pyc` beside `helper.py` or `run.<tag>.pyc` | Not loaded | Not loaded | Refused |
| Symlinked `run.py` in skipped or `_lib` folder | Loads target's `helper.py` (3.9–3.13) | Untested | Refused (`symbolic_link`) |
| `_lib/__pycache__/x.<tag>.pyc` with external `x.py` | Loads | Loads | Refused (`python_outside_folder`) |
| `_lib/__PYCACHE__/x.<tag>.PYC` | Loads on macOS | Same | Refused |
| `_lib/__pycache__/ſhared.<tag>.pyc` (`ſ` fold) | Loads on macOS | Untested | Refused |
| Unlistable `_lib/__pycache__/` (`chmod 311`) | Loads | Untested | Refused |
| `_lib/pkg/__init__.py` shadowing named module | Loads shadowed module | Untested | Refused |
| Bare `_lib/x.pyc` beside `x.py` | Not loaded | Not loaded | Refused |
| `_lib/x/__init__.py` or `__init__.pyc` | Loads package first | Loads | Refused |
| Fake `_lib/x.cpython-*.so` | Tries `.so` and errors | Same | Refused |
| Named pipe serving different bytes per open | Ran planted bytes earlier | Same | Refused before open |
| `sitecustomize.py` beside `run.py` | Not loaded | Not loaded | Fails on hash mismatch |

Tested interpreters: macOS Python `3.9.6`, `3.10.22`, `3.11.6`, `3.12.8`, `3.13.6`, `3.15.2`; Linux `3.11.18`, `3.12.3`, `3.13.18` (621 planted runs after the final change). Only Apple's `3.9.6` uses `~/Library/Caches/com.apple.python` when unflagged. Virtual environments and `uv` (3.13) behave identically. Note: the matrix test generator script stays outside the repo.

**Performance cost.** Adds one non-reading directory listing per fingerprint (two per run). Median wall times across 9 runs:

| Command | Mac (arm64, APFS) | Linux (x86-64, ext4) |
|---|---|---|
| `invntr list` over 116 instruments (Linux skips 94 unbuilt) | 1848 → 1874 ms (+1.4 %) | 27 → 28 ms (+4 %) |
| `invntr run beam` (shelf pack) | 59 → 58 ms | 37 → 37 ms |
| `invntr run` on 50,002-file Python folder | 7197 → 7138 ms | 384 → 423 ms (+10 %) |
| `invntr list` on 50,002-file folder | 3659 → 3635 ms | 234 → 251 ms (+7 %) |
| Sweep of 300 `numpy` members, 4 parallel | 6.8 → 6.7 s | 6.2 → 6.2 s |

*(Note: Linux and sweep numbers ran one round before entry-type checking, which added one `stat` per directory.)*

### What the kernel passes on to Python

For every run, the kernel sets `HOME`, `TMPDIR`, `TEMP`, `TMP`, `XDG_CACHE_HOME`, `XDG_CONFIG_HOME`, `MPLCONFIGDIR`, `PYTHONDONTWRITEBYTECODE`, and `BENCH_INSTRUMENT_DIR`, and deletes `PYTHONPYCACHEPREFIX` (`prepare` in `src/sandbox.rs`). All other caller variables pass through.

Source builds start from a clean environment keeping only `PATH` and `RUSTUP_HOME`, while setting build-private `HOME`, `CARGO_HOME`, and `TMPDIR` (`sandboxed` in `src/build.rs`). Variables below (from `python3.13 --help-env` and `site`) affect Python execution under caller control:

| Variable | Effect | Behavior through kernel |
|---|---|---|
| `PYTHONPYCACHEPREFIX` | Stores bytecode caches centrally away from source folders. | Previously bypassed #42 checks (`K = 99`). **Removed on every run**; tests verify this fix. Run-private `HOME` isolates Apple `python3` cache too. |
| `PYTHONPATH` | Prepends import folders before stdlib/site-packages, after script folder (or before it with `PYTHONSAFEPATH`). Ignored under `-E` and `-I`. | Overrode `fractions` in tests and external `_lib/shared.py` if path-appended. |
| `PYTHONUSERBASE` | Points Python to alternate user site packages and `.pth` startup files. | Executed startup `.pth` code in tests. |
| `PYTHONWARNINGS` | Imports modules named by warning class filters at startup. | Executed named module at startup in tests. |
| `PYTHONOPTIMIZE` | Disables `assert` checks (and docstrings at level 2). | Skipped `assert` statements in tests. |
| `PYTHONSAFEPATH` | Drops script directory from `sys.path`. | Triggered missing `helper` error in tests. |
| `PYTHONHOME` | Replaces standard library root. | Stopped startup unless pointing to valid stdlib. |
| `PYTHONNOUSERSITE` | Disables user site packages. | Blocked `PYTHONUSERBASE` in tests. |
| `PYTHONSTARTUP` | Runs before interactive REPL only. | No effect in batch runs. |
| `PYTHONCASEOK` | Case-insensitive module imports on macOS/Windows. | Bytecode is always blocked and source stays hashed. |

Other Python behavior flags (`PYTHONHASHSEED`, `PYTHONINTMAXSTRDIGITS`, `PYTHONUTF8`, `PYTHONIOENCODING`, `PYTHON_FROZEN_MODULES`, `PYTHONBREAKPOINT`, `PYTHONPLATLIBDIR`) and Linux dynamic loader flags (`LD_PRELOAD`, `LD_LIBRARY_PATH`) remain untested.

Rejected designs:

- **Redirecting bytecode to run scratch (`PYTHONPYCACHEPREFIX`):** Tripled `numpy` 300-member sweep times (from 6.7 s to 19.2 s Mac, and 6.3 s to 21.7 s Linux). It also missed `-E`, `-I`, and Python < 3.8.
- **Extension blocklists:** Missed `.PYC` case variants and symlinks.
- **Hashing `*.pyc` or case-insensitive skips:** Would mutate shelf fingerprints.
- **Python `--check-hash-based-pycs always`:** Still trusts forged mtime/size bytecode headers.

## What it does not prove

- **Swapping files out and back between gate and exit.** End checks read final disk state only. Mid-run swaps restored before exit escape detection (unseen and untested).
- **Filesystems lacking trusted change times (`ctime`).** The hash cache (`sha256_file` in `src/lab.rs`) keys on size, `mtime`, inode, and `ctime`. In-place same-size edits resetting `mtime` fail on POSIX filesystems because `ctime` moves (unit tested). FAT, exFAT, some network mounts, Windows (no `ctime`), and one-second timestamps (`HFS+`, `ext3`) remain vulnerable and untested.
- **Detached child processes.** Checks run when the main instrument process exits. Background children writing outputs afterward are not awaited (untested).
- **External runtime environment.** Fingerprints never cover system Python, site-packages, system libraries, `PATH` executables, caller env vars, appended import folders, or deliberate reads of `.DS_Store`.
- **Threat boundary and command assumptions.** Checks stop writers inside the instrument folder across start and finish. They stop neither filesystem impersonators nor hostile owners ([issue #45](https://github.com/yashodhanmohan/Invntr/issues/45)). Only leaf paths use `O_NOFOLLOW`, leaving mid-path symlinks open. Three un-fingerprinted items stay allowed: `.DS_Store`, non-Python `target/` files, and direct-command AppleDouble `bin/._<program>` files. Commands targeting `.DS_Store` or `target/` directly escape hashing ([issue #48](https://github.com/yashodhanmohan/Invntr/issues/48)); the registry rejects `target/` commands and shelf manifests avoid all three. On exFAT, AppleDouble `bin/._<program>` carries attributes while embedded Mach-O `codesign` signatures remain hashed inside the executable. Quarantine attribute checks left hashes unchanged; resource forks stay unchecked.
- **Journal mutability.** Lab owners retain local write access to `journal.jsonl`; this gate prevents accidental drift and swapping tools, not owner edits.

## What each kind of instrument can load that its fingerprint does not cover

Inspected across all 116 shelf manifests (`command` and `hash_files`, 12 December 2026) and wrapper sources without planting adversarial inputs:

| Kind | Shelf count | In fingerprint | Un-fingerprinted dependencies |
|---|---|---|---|
| Shelf pack binaries (`{dir}/bin/...`) | 106 | Folder including `bin/` and named binary | System libraries (`libc`, `libm`); `draft`/`drawing` load fonts from system paths and `CADCRAFT_SHXPATH`; caller env vars pass through (`src/sandbox.rs`). |
| Wrappers starting external helpers | 4 (`circuit`, `fea3d`, `solid`, `drawing`) | Named helper binaries (`ngspice`, `gmsh`, `solidcraft-cli`, `bench-draft-cli`, `bench-solid`) | Files helpers read externally, such as `ngspice`'s hardcoded `/opt/bench-ngspice/share/ngspice/spinit`. |
| Source packages (`Cargo.toml`) | 10 | Source tree, `Cargo.lock`, and built binaries | Non-Python `target/` files (unless command executes `target/` directly). All 10 shelf packages read only `request.json` and staged inputs. |
| Python scripts (`python3` or `uv`) | 0 (used in examples/e2e) | Entire closed folder | Python interpreter, stdlib, packages, `uv` envs, caller env vars, script-appended paths. |
| Shell/`PATH` commands (`sh`, etc.) | 0 | Entire closed folder | Shell executable and any external sourced files. |

## Would running from a private copy close the gap?

Not built for ordinary runs. Copying fingerprinted files into run-private storage before hashing and executing isolates mid-run live edits, requiring:

- **Path rewriting:** Updating `{dir}` and `BENCH_INSTRUMENT_DIR` cleanly so `bench-solid`, `bench-circuit`, and `bench-drawing` locate sibling helpers inside the mirror layout.
- **Cross-folder copies for `drawing`:** Copying `{dir}/../solid/bin/...` rather than symlinking live binaries.
- **`{bench_bin}` copying:** Relocating binary paths when used (zero shelf instruments use `{bench_bin}`).
- **`uv` path sensitivity:** Creating mirrored paths per run would rebuild `uv` environments repeatedly (`sandbox.rs:75`, zero shelf instruments use `uv`).
- **Sandbox visibility:** Sandboxes already allow reading the live shelf folder, so hardcoded paths still reach live files unless changed. Private copies primarily stop concurrent update races (`git pull`, `rsync`, upgrades), not local attackers.

Mirror copy overhead benchmarked on `solid` (263 MB across 10 files; Linux uses a 263 MB data stand-in):

| Operation | Mac (arm64, APFS) | Linux (x86-64, ext4) |
|---|---|---|
| Byte-for-byte copy | 0.06–0.14 s | 0.076 s |
| Copy-on-write clone | 0.007 s | Unsupported on ext4 |
| Hard links | 0.004 s | < 0.001 s |
| Fresh hash of uncached copy | 0.58–0.63 s | 0.091 s |

Full copy + rehash costs ~0.7 s per `solid` run on Mac (~0.17 s Linux), whereas clones/shared snapshots amortize copy overhead.

**Built for staged versions only (plan step 8).** `invntr upgrade stage` grades a next version from a mirror in `.invntr-staged/<id>/next/`, copying sibling files such as `drawing`'s `solid/bin/...` ([upgrades.md](upgrades.md)). Ordinary runs and `invntr admit` still use the live folder. Staged runs record `"kind": "staged_selftest"` and `"upgrade": "<id>"` and never admit anything. Staging also writes `"kind": "upgrade"` records with `"step": "registered"` or `"withdrawn"`. Those records omit `status` and `readings` and keep `from_hash`, `to_hash`, `from_version`, `to_version`, `group`, `members`, and `staged`. Registered records also hold staged run IDs and accepted loosening reasons.

**Recommendation for ordinary runs: defer.** Most accidental updates involve sweeps or upgrades without restoring files pre-exit. Existing guards (one-version sweeps in step 7, plus planned lease switches in step 9) cover practical failures. The `.invntr-staged/` mirror gives a ready foundation if read-only content-addressed snapshots are added later.

## What the check costs

The kernel fingerprints before the gate and again post-run using the in-process hash cache (`Instrument::fingerprint`). Post-run checks walk directories, re-read `instrument.json`, and validate file stats. Benchmarks on `solid`:

- Single `invntr run solid`: pre-gate 0.58–0.63 s; post-run 0.46–6.3 ms (5 runs, Mac arm64).
- Sweep of 1,000 `solid` members (4 parallel, Mac arm64): post-run checks took 0.81 s total (median 0.52 ms, max 27 ms). Full sweep times overlapped noise (17.7–19.0 s vs 18.5–21.7 s).
- Linux (x86-64, 263 MB stand-in): pre-gate 0.091 s; post-run 0.05–0.08 ms; 1,000-member post-run total 0.072 s.

## Tests

- **`cargo test` (post-run hash check):** `run::tests` covers swapped-in held scripts across records/journal/store, selftest mid-case drift, refusal-case isolation, replay failure, deleted post-run files, and calibration warnings. `mcp::tests` checks MCP error class, reason, and next steps. Each fails without the fix.
- **`tests/e2e.py` section 22:** Holds sweep members mid-run via marker files (no sleep hacks) while replacing files before reads or mid-run with admitted or unadmitted versions. Confirms `failed` records, kept logs, and zero contamination of sweep tables, CSVs, studies, store objects, or pages. Section 21 verifies held members similarly.
- **Manual/code-inspected gaps:** Switching files inside `invntr admit` mid-case (verified manually; end-of-selftest moves covered in MCP tests). Registry verifier jobs skip submission cleanly if package files mutate mid-run (read from code).
- **`cargo test` (closed folder, issue #42):** `instrument::tests` covers hash sensitivity, unreadable folders, and non-UTF-8 Linux paths. It blocks links (dangling or Emacs locks), pipes, sockets, `.venv`, `node_modules`, and external Python references. `run::tests` tests every planted bytecode/symlink/pipe/shadow case against native `python3 -B`, non-blocking `invntr list` on open pipes, MCP tool lists/errors, `PYTHONPYCACHEPREFIX` scrubbing (`sandbox::tests`), and `registry-core` package validation.
- **`tests/e2e.py` sections 3, 23, 24:** Exercises CLI, sweeps, `registry submit --dry-run`, and MCP across planted shapes, verifying zero leaked outputs. Section 24 renames folders containing `{bench_bin}` literals. Section 3 permits direct-command AppleDouble headers while refusing spoofed `bin/._fake` bytes and appended zips. (Before fixes: `0.2.3`/prior `main` failed 32 checks across 324; earlier iterations failed 1–12.)
- **Manual & partial coverage:** Attached disk-image mount points refuse cleanly on macOS and recover after detach. Untested on refused folders: `invntr stale`, `replay`, `publish`, recipes, bubblewrap sandboxes, Apple `/usr/bin/python3` for `e2e.py`, and Worker invites settings 2–3. Worker e2e passed locally under invite-only mode.
- **`source_hash` (issue #11):** `run::tests` checks equal script hashes, distinct source-package hashes preserved across rebuilds, and gate refusals. `tests/e2e.py` sections 4 and 17 confirm CLI parity between `admit` and `run` records (bringing acceptance suite to 326 checks).
- **One version per sweep/calibration (issue #11 step 7):** `run::tests` verifies refusal messages (`a_pinned_run_refuses_files_other_than_the_ones_it_started_on`), failed calibration/sweep hints (`a_calibration_or_sweep_with_no_trial_on_its_first_files_says_to_run_it_again`), and dual warnings (`a_calibration_with_a_run_across_a_file_change_warns_and_is_not_ok`). `tests/e2e.py` sections 21, 22, and 25 bring total checks to 333 (10 fail at commit `36b049b`). Not tested: `--jobs > 1` swaps, byte-identical mid-sweep reverts, and MCP refusal phrasing for pinned sweeps.
