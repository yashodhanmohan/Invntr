# Planned upgrades: stage the next version, then switch

Design for [issue #11](https://github.com/yashodhanmohan/Invntr/issues/11). Status: steps 1–8 built (`0.2.4`); steps 9–11 not built. Second draft (11 December 2026) after independent review; source line numbers refer to `main` at `72ccd8a`. Section 2 baseline cases ran on `a65ef28` (only `src/mcp.rs` and `tests/e2e.py` differed later).

## The idea in five lines

1. Each admitted instrument binds to one exact fingerprint; the gate never honors a second one.
2. `invntr upgrade stage` copies the next version to an external mirror, builds it, runs new and old known answers, checks for loosening, and records `next` in `admissions.json`.
3. Planned `invntr upgrade switch` will wait for active work, log the switch, swap folders atomically, and update `admissions.json` under one lock.
4. Across a switch, active sweeps finish on the starting version, chains continue without re-admitting, and direct shelf edits still fail.
5. No MCP tool stages or switches upgrades. The registry Worker changes only to tighten loosening checks (step 3).

Optionally honoring arriving files after a set date (`not_before`) remains an unbuilt layer ([section 9](#9-the-optional-layer-honour-the-next-files-on-arrival-with-a-date)).

---

## 1. What the review changed

Review findings are posted on [pull request #35](https://github.com/yashodhanmohan/Invntr/pull/35#issuecomment-7627702529). All code claims were re-checked against source and finding 1 was re-run (section 2, case F). Row 10 combines review items 10–12.

| # | Finding | Verdict | Why | Where |
|---|---|---|---|---|
| 1 | Loosening check misses added tolerances and added `equals` | Adopted | Verified both slipped past (`diff.rs:79-90` only checked existing keys). | §3 rule 3, §8 step 3 |
| 2 | Promotion lacks compare-and-swap | Adopted | Only `switch` promotes, after re-reading and re-checking under lock. | §3 rule 6 |
| 3 | MCP can erase registrations and break `not_before` | Adopted in part | `not_before` moved to optional layer; blocking `invntr_registry_install` while `next` exists dropped. | §5, §9 |
| 4 | Leases leak on `?` returns and race `switch` | Adopted | Early returns at `run.rs:50`, `:77`, `:113`, `:161`, `:185`, `:189` skipped cleanup; use RAII `flock` guards. | §3 rule 5 |
| 5 | Simpler explicit-switch design meets issue | Adopted | Made core design; arrival-based promotion moved to optional layer. | §3, §9 |
| 6 | Parked manifests need synthetic hashes and break old kernels | Adopted | Mirror sits outside `instruments/` so older `scan` skips it. | §3 rule 2 |
| 7 | `drawing` hashes `solid` binaries | Adopted | `instruments/drawing/instrument.json` names `{dir}/../solid/bin/bench-solid`; stage dependents together. | §3 rule 2 |
| 8 | "Only a person can register" overstates guarantee | Adopted | Clarified shell vs MCP threat model; `switch` requires matching journal record. | §3 rule 6, §5 |
| 9 | Review sessions could promote | Adopted (moot) | Runs never promote in core design; applies only to optional layer. | §9 |
| 10 | Reader list omitted `crates/view`; value ref note & "pinned" unclear | Adopted | Added `crates/view/src/app.rs:55` and `follow.rs:394`; defined pinned key; noted `mcp.rs:201` read vs `:213` check. | §6, §7, §8 step 1 |

---

## 2. The cases, as they behave today

Baseline scenarios in a scratch lab using script instrument `scale` (`y = 2x`, known answer `x = 3 → 6`) and shelf package `fusion_reactivity`. Lines tagged `(printed by a script)` summarize JSON/journal output.

**A. Mid-sweep edit.** Start `invntr sweep scale --grid=x=1:20:20 --jobs=1`. Three seconds in, edit version `1.0.0 → 1.0.1` with a comment.

```text
sweep r0003: 20/20 members done
"status": "ok", "completed": 6, "failed": 14, "failed_by_status": {"refused": 14}
r0010 refused 1.0.0 e75c4fe110d7 scale changed since it passed its selftest     (printed by a script)
```

Earlier kernels printed stale `1.0.0` alongside the `1.0.1` hash (`sweep.rs:255`, `run.rs:50-53`, `calibrate.rs:1024`). `invntr replay r0010` wrongly advised fixing inputs. (Fixed in step 2 and step 7.)

**B and E. Re-running recipes after instrument updates.** Chain `x=4`, then `x=@r0027:y`. Version bump with identical math gave: `scale agrees the recipe was made with scale 1.0.1; this lab has 1.0.2`. Math edit keeping the same version gave:

```text
2 steps differ from the recipe and 0 failed
scale differs version_note= None                                                 (printed by a script)
"disagree": ["scale"]  ...  {"here": 12, "reading": "y", "there": 8}             (invntr agree)
```

Recipes saved versions only (`recipe.rs:144`, `:151`, `:490-492`), while `invntr agree` paired by version (`twin.rs:54-61`). Code edits without bumps reported cross-lab disagreements.

**C. `invntr registry install --replace` mid-study.** Simulated via `write_folder` swap (`registry.rs:744-755`, not hit against live Worker). Next step refused with `scale changed since it passed its selftest`. Unbuilt source packages fail at `run.rs:50` with zero journal lines: `invntr: fusion_reactivity is not built yet: ...`.

**D. Failed selftest drops current admission.** Admit `scale`, break `run.sh`, admit (`admitted 0 of 1`), restore original `run.sh`. Kernel refuses with `scale has not passed its selftest` because `admit` wiped `admissions.json` (`run.rs:752-754`).

*Tried and dropped (12 December 2026):* keeping old admission on failed in-place `admit` ([pull request #53](https://github.com/yashodhanmohan/Invntr/pull/53)) closed after three reviews. Reviewers bypassed start/end hash checks via intra-folder links, path symlinks, and FUSE mounts.

Step 8 (`invntr upgrade stage`, built 12 December 2026) solves Case D by testing inside an isolated mirror. Failed staging never touches `admissions.json`, verified byte-for-byte in acceptance test section 27.

**F. Loosened known answers evade registry diff.** Program `y = 3x`, case `x = 3 → 6`:

```text
{"value": 6, "rel_tol": 1e-9}                  -> admitted 0 of 1 instrument
{"value": 6, "rel_tol": 1e-9, "abs_tol": 1e9}  -> admitted 1 of 1 instrument
{"value": 6, "rel_tol": 1e-9, "equals": 9}     -> admitted 1 of 1 instrument
```

`run::check` checked `equals` first and took the wider tolerance (`run.rs:790-800`). `diff::packages` skipped newly added keys (`diff.rs:79-90`), hiding loosening on submit (`api.rs:285`). (Fixed in step 3.)

---

## 3. The design

### The record

`admissions.json` keeps existing fields and gains an optional `next` object ignored by the execution gate:

```json
"scale": {
  "hash": "38544dbfe68f0fd52ad81858a3b46ed4b9dad63d17555ff9a19dd79d8e2f53b3",
  "version": "1.0.0", "time": 1797004000.1, "cases": 1,
  "next": {
    "hash": "e75c4fe110d7088192327c5219b5aaea0a82b2e5d5f818d00e46dc8d01deece6",
    "source_hash": "e75c4fe110d7088192327c5219b5aaea0a82b2e5d5f818d00e46dc8d01deece6",
    "version": "1.0.1",
    "from_hash": "38544dbfe68f0fd52ad81858a3b46ed4b9dad63d17555ff9a19dd79d8e2f53b3",
    "from_version": "1.0.0",
    "group": ["scale"],
    "staged": "/work/lab/.invntr-staged/u7f3a/scale",
    "record": "r0041",
    "selftest_runs": ["r0040"],
    "cases": 1,
    "old_cases_passed": 1,
    "loosens": [],
    "source": {"kind": "folder", "path": "/work/scale-1.0.1", "tree_hash": "..."}
  }
}
```

- `hash` is `Instrument::hash` (`instrument.rs:93`), covering folder, `hash_files`, and staged-built binaries. `source_hash` matches the registry-signed `Instrument::source_hash` (`instrument.rs:75`).
- `group` names all co-staged dependents (rule 2). Each member stores a `next` entry pointing to the shared upgrade `record`.
- `source` uses `{"kind": "folder", ...}`, expanding in step 10 to `{"kind": "registry", "registry", "registry_key", "archive_sha256", "index_signature", "check_state"}`.

Each lifecycle transition writes one journal record (`kind: "upgrade"`, `step: "registered" | "withdrawn" | "switched"`) carrying `from_hash`, `to_hash`, `from_version`, `to_version`, `group`, and switch timestamp. Nothing local is signed because local keys add no security against disk writers. Registry sources verify via the existing pinned-key signature over `index_message` (`protocol.rs:46`), keeping kernel `0.2.3` compatibility.

### The commands

```text
invntr upgrade stage <name> --from=<folder> [--with=<name>,...] [--accept-loosened]
invntr upgrade stage <name>@<version>                           [--accept-loosened]   (plan step 10)
invntr upgrade switch <name> [--wait=<minutes>]                                       (plan step 9)
invntr upgrade withdraw <name>
invntr upgrade status [<name>]
```

### The rules

1. **Stage only admitted files.** Current entry `hash` must match disk files. Versions must parse as `MAJOR.MINOR.PATCH` (`manifest::parse_version`) and increase strictly. Unchanged co-staged dependents may keep their version while updating `hash` for rebuilt dependency binaries. Only one `next` may exist per instrument until withdrawn.
2. **Staging mirror and ordering.** Mirrors sit beside the shelf at `<instruments>/../.invntr-staged/<id>/`. Staging copies files, builds sources, hashes (`h0`), runs tests, re-hashes against `h0`, checks loosening, logs `registered`, and updates `admissions.json` under lock. A crash before journaling leaves only an unlisted folder reported by `upgrade status`.
   - **Dependents.** Staging finds every admitted instrument whose `hash_files` reaches into a staged folder (`drawing` -> `solid`). Unspecified dependents copy unchanged from the lab and grade against the new dependency; failing dependents block staging without `--with`.
   - **Sandbox (as built in step 8).** Mirrors hold real regular copies with zero symlinks, so `sandbox::prepare` treats the mirror directly as the instruments directory. Shelves kept inside `$HOME` stay hidden where sandboxes block `$HOME`. Mac (`HOME` on shelf parent) and Linux CI pass mirror isolation tests (`base 1.1.0 failed 1 of 1 known answers in staging`).
   - **Isolated mirror copies.** Staging copies admitted `from/` files and checks hashes before testing old cases. It copies `--from` into `next/` and mirrors external `hash_files` relatively. Every copy rejects links and pipes (regular files only). Live or `--from` edits never affect staged runs (acceptance test section 27). **Not covered:** processes mutating and restoring files inside `.invntr-staged/` itself during grading ([upgrades.md](../upgrades.md)).
   - **Source builds (checked in step 8).** Staging omits `bin/` and `target/`, running `build::build` cleanly inside `next/<name>/bin/` so planted `--from` binaries never run.
   - `_lib` staging stays unsupported (0 of 116 shelf instruments reference `_lib`).
3. **Pass both new and current cases.** Staging runs new known answers (including refusals) plus old cases against the new build. Loosening (`diff::packages`) or failing old cases blocks staging unless `--accept-loosened` is passed for schema or tolerance changes. New cases can never be overridden. Accepted reasons store in `next.loosens` and future `switched`/run records. Failed staging changes nothing.
4. **Gate ignores `next`.** Pre-switch execution always uses live files. Nothing except explicit `switch` promotes `next`.
5. **Leases (plan step 9).** Every execution entrypoint acquires a shared `flock` on `<instruments>/../.invntr-leases/<name>.lock` via RAII guard before loading `instrument.json`. Sweeps and calibrations hold leases for their full duration. `switch` acquires `<name>.gate` exclusively to stop new callers, then `<name>.lock` exclusively to drain active work up to `--wait` (default 30 min) before failing with `3 calls of scale are still running; nothing was switched`. Kernel exit releases locks automatically. Windows lock behavior remains unchecked.
6. **Atomic switch (plan step 9).** Under exclusive locks on leases and `admissions.json`, verify live hash equals `from_hash`, staged hash equals `next.hash`, and journal holds matching `registered`. Log `switched`, swap folders via `<name>.prev`, verify live hash equals `next.hash`, atomically rewrite `admissions.json` (preserving `upgraded_from`, clearing `next`), and remove mirror. Re-running `switch` after a crash finishes pending renames using `switched` before writing `admissions.json`, keeping the gate fail-closed in between.
7. **Withdraw.** Acquires locks, clears `next`, deletes mirror, and journals `withdrawn`. Post-switch downgrades use plain `invntr admit`.
8. **Pinned registry key.** `INVNTR_HOME/registry.json` (`~/.invntr/registry.json`) pins `{url, registry_key}` during `invntr registry join` (`registry.rs:466-467`; the comment at `:345` claiming first-contact pinning is inaccurate). Signatures verify strictly against the pinned key.
9. **Run records.** Store `instrument_hash` and co-read `version` ([`docs/run-records.md`](../run-records.md)). Chains spanning a switch mix versions honestly. Value/file reference provenance records source versions without blocking chains (`run.rs:553-556`, `:162-165`).
10. **Pinned sweeps and calibrations (done in step 7).** Sweeps and calibrations pin starting hashes via `Plan.pin` and refuse live changes (`"refusal": "other_version"`), warning with completed counts ([run-records.md](../run-records.md#one-version-per-sweep-and-calibration)).

### The issue's test, against the switch alone

Stage `1.0.1`, start a 20-member sweep, and call `switch` mid-sweep. The sweep finishes on `1.0.0`, `switch` completes, and later steps run `1.0.1` without re-admitting. Editing one live byte still trips the gate (`changed since it passed its selftest`).

---

## 4. What is still refused

| Case | Where | Message |
|---|---|---|
| Direct edit outside `switch` | gate | `scale changed since it passed its selftest` |
| Fails own or current cases | `stage` | `scale 1.0.1 failed 1 of 2 known answers in staging (its own: 1 of 1 passed; 1.0.0's: 0 of 1 passed); nothing was registered and 1.0.0 stays admitted` |
| Loosens known answers | `stage` | `scale 1.0.1 loosens its known answers: <reasons>. Nothing was registered and 1.0.0 stays admitted` (`--accept-loosened` records reasons) |
| Dependent fails | `stage` | `drawing's fingerprint includes solid's files; drawing failed 2 of 9 known answers against solid 1.4.0. Stage both: --with=drawing and drawing's next version` |
| Not admitted or drifted | `stage` | `scale is not admitted for the files on disk; there is nothing to upgrade from. Run invntr admit scale first` |
| Same version or downgrade | `stage` | `scale 1.0.0 is not newer than the admitted 1.0.1; a planned upgrade only goes up. To go back, put the old files in place and run invntr admit scale` |
| Existing `next` | `stage` | `scale already has a registered upgrade to 1.0.1 (r0041); run invntr upgrade withdraw scale first` |
| Stale registration | `switch` | `scale's registration was made for 1.0.0 (38544dbfe68f); this lab has 1.0.2 admitted now. Withdraw it and stage again` |
| Missing `registered` record | `switch`, `status` | `scale's next version has no registered record in the journal; it was not made by invntr upgrade stage. Withdraw it and stage again` |
| Mutated staged files | `switch` | `the staged files of scale no longer match what passed its known answers; withdraw and stage again` |
| Registry/key/signature errors | `stage name@ver` | Wrong registry error, missing pinned key prompt (`invntr registry join`), or standard signature/hash errors. |

---

## 5. Threats

**Baseline (code inspection).** MCP tools can overwrite code via `invntr_registry_install(replace=true)` (`mcp.rs:667-681`) and run `invntr_selftest`. Local known answers enforce correctness against MCP agents, while shell users share OS file permissions with the lab.

**No MCP registration or switch.** MCP sessions cannot stage or switch upgrades. Allowing session mutations violates [`docs/allowlist.md`](../allowlist.md) session boundaries and adds no valid power. Requiring both a `registered` journal line and `admissions.json` forces local forgers to update two files consistently (a tripwire, not a cryptographic lock).

1. **MCP edits instrument with pending `next`.** Replacing and admitting shifts `hash`, making `switch` refuse on `from_hash` safely without blocking normal installs.
2. **Allowlisted session escapes `--allow`.** Impossible: upgrades preserve instrument names, `invntr_registry_install` refuses `"registry"` under allowlists (`mcp.rs:791`), and staged folders stay uncallable outside `instruments/`.
3. **Compromised registry account or key.** Registry staging requires exact `name@version` (never unsigned `latest`, `api.rs:129-133`), pinned keys, and full local known-answer/loosening checks.
4. **Races.** `stage`, `withdraw`, `admit`, and future `switch` lock `admissions.json` and update atomically via temp-rename, fixing unlocked `save_admissions` (`lab.rs:200-204`). Post-run checks (step 4) detect external swaps during execution, and `ctime` cache keys (step 2) close same-size mtime tampering.

---

## 6. What each reader shows across a switch

Planned post-switch reader outputs (step 11); before staging, or between `stage` and `switch`, execution behavior stays unchanged:

| Reader | Change |
|---|---|
| Run records | Co-read `version` (step 2), `source_hash` (step 5), plus `loosens` from `--accept-loosened`. |
| `invntr stale` | Notes upgrade reason: `scale moved from 1.0.0 to 1.0.1 by a planned upgrade (r0041)`. |
| Recipes | Steps store `"made_with": {"version", "instrument_hash", "source_hash"}`; mismatched `source_hash` at matching version warns `same version, different files` (noting native binaries differ cross-host). |
| `invntr agree` | Reports multiple codes per version locally; matches scripts/source packages across labs by `source_hash` and compiled packs by version. |
| Published pages | Resolves historical version labels from run records; studies spanning switches print transition line naming both versions, run ranges, and upgrade record. |
| MCP | `run_scale` notes staged upgrades; `invntr_instruments` exposes `next`; `catalogue_version` includes `next=<hash>` to trigger `list_changed`. |
| `crates/view` | Reads `admissions.json` via shared `Lab::admission` helper, ignoring `next` (step 1). |
| Registry site | No change. |

---

## 7. Designs considered and dropped

1. **Auto-honor next hash on file arrival with date:** Deferred to optional section 9.
2. **Version ranges in admissions:** Lets source edits slip past unchanged version strings.
3. **Multiple unrelated admitted hashes:** Permits silent buggy rollbacks without lineage.
4. **Fix only in `recipe run --admit`:** Leaves sweeps, interactive agents, and drift checks broken.
5. **Side-by-side multi-version directories:** Changes tool names, allowlists, and recipes everywhere.
6. **Registry-announced `next`:** Lets compromised accounts target all labs and still relies on local tests.

---

## 8. Implementation plan

One PR per step. Only step 3 deployed on the Worker; all other steps ship in kernel releases.

| # | Step | Files | Test |
|---|---|---|---|
| 1 | **One admission check (`registry-core`).** Shared verdict (`Admitted`, `NotAdmitted`, `Changed`, `Unhashable`) wrapped by `Lab::admission` across kernel and `crates/view`. **Done.** | `crates/registry-core/src/admission.rs` and callers | Workspace tests + unit tests per verdict. |
| 2 | **Atomic register, co-read `version`, `ctime` cache key.** **Done.** | `lab.rs`, `run.rs`, `sweep.rs`, `calibrate.rs` | Concurrent admits, Case A version reporting, mtime-reset cache invalidation. |
| 3 | **Loosening check fix (`diff.rs`) + Worker deploy.** Flags added `abs_tol`/`rel_tol`/expectation keys, defaulted inputs, dropped `hash_files`, and un-fingerprinted commands. **Done.** | `diff.rs` and Worker `api.rs` | Case F shapes, default shifts, dropped binary flags. |
| 4 | **Post-run rehash.** Marks mutated runs `failed` (`files_changed`). **Done.** | `run.rs`, `mcp.rs`, `tests/e2e.py` | Held-sweep file swaps (section 22). |
| 5 | **`source_hash` in run records.** **Done.** | `run.rs`, `tests/e2e.py` | Scripts vs rebuilt source packages (sections 4, 17). |
| 6 | **Dropped #53, kept error cleanup.** Ensures interrupted selftests clear prior admissions first. **Done.** | `run.rs` | `a_selftest_stopped_by_an_error_removes_the_admission`. |
| 7 | **Pinned sweeps/calibrations (`Plan.pin`).** **Done (`0.2.4`).** | `run.rs`, `sweep.rs`, `calibrate.rs`, `tests/e2e.py`, `docs/run-records.md` | Unit tests + e2e sections 21, 22, 25 (333 checks; `36b049b` fails 10). |
| 8 | **`stage`, `status`, `withdraw`.** **Done (`0.2.4`).** See [docs/upgrades.md](../upgrades.md). | `src/upgrade.rs`, `run.rs`, `main.rs`, `tests/e2e.py`, `docs/upgrades.md` | e2e section 27 (immutability, loosening, dependents, source build, swaps, MCP) on Mac & Linux CI. |
| 9 | **`switch` with leases.** `flock` leases, CAS rename swap, crash recovery. | `upgrade.rs`, `run.rs`, `sweep.rs`, `calibrate.rs`, `lab.rs`, `tests/e2e.py` | Issue test + concurrent `switch`/`withdraw`, crashed/stale locks, missing journal records, both OSes. |
| 10 | **Registry staging (`stage name@version`).** Exact version + pinned key checks. | `registry.rs`, `upgrade.rs`, Worker `e2e.py` | Bad signature, wrong registry, missing pin, downgrade, Case C Worker test. |
| 11 | **Section 6 reader outputs.** | `recipe.rs`, `twin.rs`, `stale.rs`, `publish.rs`, `mcp.rs`, docs | Case E (`same version, different files`), two-code `agree`, page transition lines, MCP descriptions. |

Older kernels ignore `next` safely, and their `admit` clears `next` (fail closed).

---

## 9. The optional layer: honour the next files on arrival, with a date

**What it would add.** The gate could honor `next.hash` after a `not_before` timestamp, auto-promoting on first run for `git pull` or `rsync` workflows without running `switch`.

**What it costs.** Every run becomes a writer of `admissions.json`, reintroducing compare-and-swap locks inside `run.rs`, needing exclusions for replays and reviews, and breaking `invntr_registry_install` before `not_before`. Source packages still lack `bin/` on pull, and staging must already run on the target machine (cross-OS pack hashes differ anyway).

**Recommendation: do not build now.** `switch` satisfies issue #11 and solves Case D cleanly under one lock. Adding auto-promotion later would require a `NextHonoured` verdict, CAS writes inside run/sweep/calibration starts, review exclusions, and clear scheduling warnings.

---

## 10. Open decisions for the owner

1. **Optional auto-promotion layer (section 9):** Recommended no.
2. **Single-version sweeps/calibrations:** Recommended yes (shipped in step 7).
3. **Allow `--accept-loosened` registrations (tracked in run records):** Recommended yes once step 3 is active.
4. **Ship default registry public key in kernel:** Recommended yes with signed rotation records in a follow-up issue. Until then, registry staging requires `invntr registry join`.
