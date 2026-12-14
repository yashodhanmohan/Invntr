# Planned upgrades: stage the next version, then switch

Design for [issue #11](https://github.com/yashodhanmohan/Invntr/issues/11). Not built. Second
draft, 11 December 2026, after an independent review. Line numbers are from `main` at `72ccd8a`.
The cases in section 2 were run with the kernel built from `a65ef28`; since then only `src/mcp.rs`
and `tests/e2e.py` changed among the files cited.

## The idea in five lines

1. An instrument is admitted for one exact fingerprint. That stays, and the gate never honours a
   second one.
2. `invntr upgrade stage` copies the next version to a staging folder outside the shelf, builds it,
   runs its own known answers and the current version's known answers on it, and checks it does
   not loosen them. Then it writes `next` into the admission record. The gate ignores `next`.
3. `invntr upgrade switch` waits until no run, sweep or calibration of that instrument is going,
   journals the switch, swaps the folder, and rewrites the admission record, all under one lock.
4. A chain that spans the switch keeps going without a selftest; a sweep finishes on the version
   it started with; any edit that did not come through `switch` is refused as today. The switch
   updates the lab it runs in; another lab on the same shelf sees drift and admits again.
5. No MCP tool stages or switches. The registry Worker changes only to close a gap in its own
   loosening check (step 3 of the plan).

Honouring the next files when they arrive by another route (a `git pull`, an `rsync`), with a
date, is an optional last layer (section 9). The owner decides whether it is built.

---

## 1. What the review changed

The review's findings are posted on [pull request #35](https://github.com/yashodhanmohan/Invntr/pull/35#issuecomment-7627702529). Every claim it makes about
today's code was checked again against the code; finding 1 was run again (section 2, case F).
Row 10 covers the review's items 10, 11 and 12.

| # | Finding | Verdict | Why | Where |
|---|---|---|---|---|
| 1 | The loosening check misses added tolerances and added `equals` | adopted | ran it: both admitted, neither flagged (`diff.rs:79-90` only compares keys the old case had) | §3 rule 3, §8 step 3 |
| 2 | Promotion has no compare-and-swap | adopted | only `switch` promotes now, and it re-reads and re-checks under the lock | §3 rule 6 |
| 3 | An MCP session can erase a registration and defeat `not_before` | adopted in part | the honest wording is adopted; `not_before` moves to the optional layer. Refusing `invntr_registry_install` while a `next` exists is not: see section 5, threat 1 | §5, §9 |
| 4 | Leases leak on every `?` exit and race the switch | adopted | `run.rs:50`, `:77`, `:113`, `:161`, `:185`, `:189` all return before `finish`. Leases become `flock` locks held by a guard | §3 rule 5 |
| 5 | A simpler design meets the issue | adopted | it is now the design; honour-on-arrival is the optional layer | §3, §9 |
| 6 | The parked manifest needs an "as if" hash, and staging breaks older kernels | adopted | staging moves outside `instruments/`, so nothing is parked and no kernel's `scan` sees it | §3 rule 2 |
| 7 | `drawing`'s fingerprint covers `solid`'s program | adopted | `instruments/drawing/instrument.json` names `{dir}/../solid/bin/bench-solid`. Staging stages dependents together | §3 rule 2 |
| 8 | "Only a person can register" is overstated | adopted | the honest sentence is in section 5; `switch` requires the matching journal record | §3 rule 6, §5 |
| 9 | Review sessions would promote | adopted, moot in the trunk | runs never promote now; it applies only to the optional layer | §9 |
| 10 | Reader list misses `crates/view`; "a run already says so" overstated; "pinned key" vague | adopted | `crates/view/src/app.rs:55` and `follow.rs:394` read `admissions.json` themselves. The note at `run.rs:553-556` is a units note on value references only. "Pinned" now has an exact meaning. One correction to the review: the line it gives as `mcp.rs:201` is the `admissions()` read in `tools()`; the comparison is at `:213`. Both are cited | §6, §7, §8 step 1 |

---

## 2. The cases, as they behave today

A scratch lab with a script instrument `scale` (`y = 2x`, known answer `x = 3` gives `6`), and the
source package `fusion_reactivity` copied from the shelf. Lines marked "printed by a script" are
journal or JSON fields printed by a short script, not the kernel's own text.

**A. A sweep, and the instrument is edited in place halfway.** `invntr sweep scale
--grid=x=1:20:20 --jobs=1`; three seconds in, version 1.0.0 → 1.0.1 and a comment added.

```text
sweep r0003: 20/20 members done
"status": "ok", "completed": 6, "failed": 14, "failed_by_status": {"refused": 14}
r0010 refused 1.0.0 e75c4fe110d7 scale changed since it passed its selftest     (printed by a script)
```

Refused members carry `1.0.0` beside the 1.0.1 fingerprint: the sweep loads the instrument once
(`sweep.rs:255`); `execute` hashes the disk (`run.rs:50`) but takes the version from memory
(`run.rs:53`). Calibrations too (`calibrate.rs:1024`, `:746`). `invntr replay r0010` says `fix its
inputs and run again`; the inputs were fine.

**B and E. A recipe run again after its instrument changed.** A two-step chain (`x=4`, then
`x=@r0027:y`) saved as a recipe. With the version bumped and the maths unchanged:
`scale agrees the recipe was made with scale 1.0.1; this lab has 1.0.2` (printed by a script).
With the maths changed and the version kept, re-admitted with a moved known answer:

```text
2 steps differ from the recipe and 0 failed
scale differs version_note= None                                                 (printed by a script)
"disagree": ["scale"]  ...  {"here": 12, "reading": "y", "there": 8}             (invntr agree)
```

Recipes keep version strings only, a sweep step's taken at save time (`recipe.rs:144`, `:151`,
`:490-492`). `invntr agree` pairs by version and inputs (`twin.rs:54-61`), so a code change showed
as a disagreement between labs.

**C. `invntr registry install --replace` while a study is in flight.** Simulated by swapping the
folder by hand as `write_folder` does (`registry.rs:744-755`); not tested against a registry (an
install from the live one adds to its public count; plan step 10 tests it with a local Worker). The
study's next step: `'status': 'refused', 'error': 'scale changed since it passed its selftest'`. A
source package arrives without `bin/`, so `run.rs:50` fails before any record (`instrument.rs:98`):
`invntr: fusion_reactivity is not built yet: ...`, 0 journal lines added.

**D. A next version that fails its known answers takes the current one down.** Admit, break
`run.sh`, admit again (`admitted 0 of 1`), put the old `run.sh` back byte for byte:
`'status': 'refused', 'error': 'scale has not passed its selftest'`, and `admissions.json` is `{}`.
`admit` removes the entry on any failure (`run.rs:752-754`).

*Tried and dropped (12 December 2026):* keeping the admission after a failed `invntr admit` in
place was built in [pull request #53](https://github.com/yashodhanmohan/Invntr/pull/53) and closed
after three independent reviews. Each round found a way to swap the admitted files in during the
selftest and back out before it ended: inside the folder, through a link or a renamed folder on the
path to it, and through a disk image mounted over it. A check of the files before and after the
selftest cannot see what ran in between, so a failed admit in place still removes the entry. Case D is solved by step 8 instead (built, 12 December 2026). Staging tests the next version inside a private mirror so a failure never touches the live admission. It leaves `admissions.json` untouched; acceptance test section 27 verifies that byte for byte.

**F. Loosened known answers are admitted, and the registry would not flag them.** Program `y = 3x`,
known answer `x = 3` gives `6`:

```text
{"value": 6, "rel_tol": 1e-9}                  -> admitted 0 of 1 instrument
{"value": 6, "rel_tol": 1e-9, "abs_tol": 1e9}  -> admitted 1 of 1 instrument
{"value": 6, "rel_tol": 1e-9, "equals": 9}     -> admitted 1 of 1 instrument
```

`run::check` reads `equals` first and takes the wider of the two tolerances (`run.rs:790-800`).
`diff::packages` compares a tolerance or an expected key only when the old case had it
(`diff.rs:79-90`), so neither change is flagged `loosens-checks`. The registry runs that diff at
submit (`api.rs:285`), so the gap is the registry's today.

---

## 3. The design

### The record

`admissions.json` keeps its entries. An entry may gain `next`, which the gate ignores:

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
    "staged": "/home/me/lab-work/.invntr-staged/u7f3a/scale",
    "record": "r0041",
    "selftest_runs": ["r0040"],
    "cases": 1,
    "old_cases_passed": 1,
    "loosens": [],
    "source": {"kind": "folder", "path": "/home/me/scale-1.0.1", "tree_hash": "..."}
  }
}
```

- `hash` is `Instrument::hash` (`instrument.rs:93`): the folder, `hash_files`, and for a source
  package the programs built in staging. `source_hash` is `Instrument::source_hash`
  (`instrument.rs:75`), which for a registry package is the `instrument_hash` the registry signs.
- `group` lists every instrument staged with it (rule 2). Each has its own entry with its own
  `next`, all with the same `record`.
- `source` is `{"kind": "folder", ...}` or, for plan step 10, `{"kind": "registry", "registry",
  "registry_key", "archive_sha256", "index_signature", "check_state"}`.

The journal gets one record per step, kind `upgrade`, `step` one of `registered`, `withdrawn`,
`switched`, with `from_hash`, `to_hash`, `from_version`, `to_version`, `group` and, for
`switched`, the time. Nothing new is signed. A lab has no key of its own, and a key on the same disk
proves nothing against someone who can write that disk. A registry source is proved by the
signature the registry already makes, `index_message(name, version, archive_sha256,
instrument_hash)` (`protocol.rs:46`), checked with the pinned key (rule 8). `index_message` does
not change: kernel 0.2.3 checks exactly that string.

### The commands

```text
invntr upgrade stage <name> --from=<folder> [--with=<name>,...] [--accept-loosened]
invntr upgrade stage <name>@<version>                           [--accept-loosened]   (plan step 10)
invntr upgrade switch <name> [--wait=<minutes>]
invntr upgrade withdraw <name>
invntr upgrade status [<name>]
```

### The rules

1. **Stage only what is admitted now.** The entry's `hash` must equal the files on disk. Both
   versions must parse as `MAJOR.MINOR.PATCH` (`manifest::parse_version`; every manifest on the
   shelf does) and the next must be higher. The exception is a dependent copied unchanged from the
   shelf (rule 2): its files and version stay, only its fingerprint moves with the program it
   covers, so it keeps its version. One `next` per instrument; a second `stage` is refused
   until the first is withdrawn.
2. **Where and in what order.** Staging builds a mirror of the shelf at
   `<instruments>/../.invntr-staged/<random id>/`: the staged instruments as real folders, every
   other folder of the shelf as a symbolic link to the live one. So `{dir}/../_lib/...` and
   `drawing`'s `{dir}/../solid/bin/bench-solid` resolve as they will after the switch, the folder is
   outside `instruments/` so no kernel's `scan` ever sees it (finding 6), and it sits on the same
   disk as the shelf so the switch can rename. The order is: copy; build a source package; hash
   (`h0`); grade; hash again and require `h0`; run the loosening check; journal `registered`; write
   `next` under the lock. A crash before the journal record leaves a folder `upgrade status` lists
   and nothing else.
   - **Dependents.** Staging lists every admitted instrument whose `hash_files` reach into a staged
     folder (today: `drawing` when `solid` is staged). Those are staged in the same mirror, as given
     with `--with`, or copied from the shelf if not given, and graded against the new program. The
     group switches together. Without `--with` and with a dependent that fails, staging refuses and
     names it.
   - **The sandbox.** The grading runs with the mirror as the instruments folder.
     *As built (step 8):* the mirror holds no symbolic links. The sandbox therefore reads the mirror **in place of** the live shelf, leaving `sandbox::prepare` unchanged. Both `{dir}` and `hash_files` paths resolve inside the mirror. Where the sandbox hides `$HOME`, a shelf inside `$HOME` stays hidden from staged runs. Shelves outside `$HOME` remain readable by full path. On macOS with `HOME` pointing to the shelf parent, staging passes, while passing the live shelf fails (`base 1.1.0 failed 1 of 1 known answers in staging`). Linux CI runs this same acceptance test.
   - **A private copy.** The selftest of a staged version must run from a private copy in the
     mirror that nothing else writes while it runs, not from the live folder or through a link
     into it. That is what keeps files swapped in and back out during the selftest from answering
     for it (the swaps that closed #53), and it also closes
     [issue #54](https://github.com/yashodhanmohan/Invntr/issues/54) for staged versions. Anything
     a staged instrument reads through a link into the live shelf (`hash_files` such as
     `drawing`'s `{dir}/../solid/bin/bench-solid`) is outside that copy, so step 8 copies it too
     or says it is not covered.
     *As built (step 8):* the mirror holds `<id>/from/` and `<id>/next/`. Staging copies admitted files from the shelf into `from/` and checks each fingerprint before using its cases. It copies next versions from `--from` into `next/`, and copies unchanged dependents from `from/`. Every copy reads regular files only and stops on links or pipes. External `hash_files` entries are copied into relative shelf paths inside the mirror; paths outside `instruments/` are refused. Staging records the copy's fingerprint in `next`. Edits, renames, or re-pointed links in `--from` or the live shelf never reach staged runs (acceptance test section 27).
     **Not covered:** processes writing inside the mirror and restoring files before grading ends (docs/upgrades.md documents this limit).
   - Building a source package inside the mirror: *checked in step 8.* The mirror copy excludes `bin/` and `target/`, and `build::build` builds the package in its work folder into `next/<name>/bin/`. Any prebuilt binary planted in `--from` never runs.
   - `_lib` cannot be staged. No manifest on the shelf names it (0 of 116), so this is not known
     to be needed.
3. **The next version passes its own known answers and the current ones.** Staging grades the
   staged manifest's cases with `run::admit`'s rules, refusal cases included, and then the admitted
   version's cases against the staged program. Both must pass. The loosening check is
   `diff::packages` after the registry-core fix (plan step 3). If the diff finds loosening or the
   current version's cases fail, staging refuses unless `--accept-loosened` is given; that is how
   a corrected known answer or a changed input schema gets through. The staged version's own cases
   are never overridden; the reasons are then kept in `next.loosens`, in the
   `switched` record and in every run record made with that version. A failure writes nothing and
   leaves the current admission alone.
4. **The gate never honours `next`.** Before the switch the old files run; after it, the new ones.
   No run, replay, review or listing writes `admissions.json` because of `next`.
5. **Leases.** Every call that can start the instrument's program takes a shared `flock` on
   `<instruments>/../.invntr-leases/<name>.lock`, by name, **before** it loads the instrument
   (`instrument::find`), and holds it through a guard until it returns, on every exit, error or not.
   So a call that waited out a switch loads the new manifest, never the old one with the new files.
   A sweep or calibration holds one for its whole span. The lock sits beside the shelf, so labs
   sharing a shelf wait for each other. `switch` first takes `<name>.gate` exclusive, which stops new
   calls from taking a lease, then the lease lock exclusive, which waits for running work: a busy
   server cannot starve it. `--wait` defaults to 30 minutes; past it, `switch` gives up with
   `3 calls of scale are still running; nothing was switched`. The OS drops a lock when its process
   dies: no process ids, no leftovers (finding 4). Not known: the lock on non-Unix builds; the
   kernel has a non-Unix branch (`lab.rs:48`), and whether a Windows build is supported was not
   checked.
6. **The switch, in order, under the exclusive lease lock and an `flock` on `admissions.json`:**
   re-read the entry; require `hash == next.from_hash`, the live files to hash to `next.from_hash`,
   the staged files to hash to `next.hash`, and a journal record `registered` with the same
   `to_hash` and `from_hash` (finding 8's tripwire). Then journal `switched`; rename each live folder
   into the mirror as `<name>.prev`; rename each staged folder into `instruments/`; hash the live
   folder and require `next.hash`; write the entry (`hash`, `version`, `cases` from `next`,
   `upgraded_from` with the old hash and version, no `next`) by temp file and rename; delete the
   mirror. The register entries of a whole group are written in that one rename.
   **After a crash**, `switch` run again finds a `switched` record with this `to_hash` and no
   register entry for it, writes no second record, and goes on from what it finds, per member:
   live files at `from_hash` and staged at `next.hash` (nothing moved): rename both; live folder
   missing with `<name>.prev` in the mirror: rename the staged one in; live at `next.hash`: nothing
   to move. Then it writes the register. Until it does, the gate refuses the moved members (fail
   closed).
7. **Withdraw** takes the same locks, removes `next`, deletes the mirror, journals `withdrawn`.
   After a switch there is nothing to withdraw; going back is `invntr admit` on the old files.
8. **A pinned key** for a registry source means: `~/.invntr/registry.json` (or `$INVNTR_HOME`) has
   `url` equal to this exact registry URL and a `registry_key`, and the signature is checked with
   that key, not with the key the server states. Today only `invntr registry join` pins
   (`registry.rs:466-467`), and the comment at `registry.rs:345` claiming first contact pins is
   wrong. This is still trust on first use, over HTTPS, at join time.
9. **What a run records.** The fingerprint that ran (`instrument_hash`), and `version` read from
   the same files at the same moment. A chain that spans a switch mixes versions; each step's
   record says which ran, and the `switched` record says when. Nothing compares versions along a
   chain today: a value reference to a run of another version gets only a units note
   (`run.rs:553-556`), and a file reference records the source run's version in `provenance` but
   compares nothing (`run.rs:162-165`).
10. **Sweeps and calibrations run one version.** Each keeps the fingerprint it started with and
    hands it to every member (`Plan.pin`, a `run::Pin`). With leases, `switch` waits for them.
    Files that change another way mid-sweep still stop the rest of the members: each is refused
    before the gate, admitted files or not, with `"refusal": "other_version"` and
    `this sweep started on scale 1.0.0 (38544dbfe68f); its files are now 1.0.1 (e75c4fe110d7). A sweep runs one version: its finished members are kept; run the sweep again for the rest`.
    One member cannot know how many others finished, so the count is in the sweep's own warning:
    `14 of 20 members were refused because the instrument's files changed during the sweep: this sweep started on ...; its files are now .... A sweep runs one version: its 6 finished members are kept; run the sweep again for the rest`.
    A calibration's trials say `this calibration started on ...` and `run the calibration again to
    fit the new files`. Done in step 7 (see `docs/run-records.md`, "One version per sweep and
    calibration").

### The issue's test, against the switch alone

Yes, it can be written without honouring a second fingerprint. "A registered upgrade passes":
stage 1.0.1, start a 20-member sweep, run `switch` while it runs; the sweep finishes on 1.0.0, the
switch then goes through, and the chain's next step runs on 1.0.1 with no selftest. "An unregistered
edit is refused": change one byte of the live folder; the next run is refused, `changed since it
passed its selftest`. That is plan step 9.

---

## 4. What is still refused

| Case | Where | Message |
|---|---|---|
| Any edit not made by `switch` | gate | `scale changed since it passed its selftest` (as today) |
| Next version fails a known answer, its own or the current version's | `stage` | `scale 1.0.1 failed 1 of 2 known answers in staging (its own: 1 of 1 passed; 1.0.0's: 0 of 1 passed); nothing was registered and 1.0.0 stays admitted` (as built in step 8) |
| Loosens the checks | `stage` | `scale 1.0.1 loosens its known answers: <the diff's reasons>. Nothing was registered and 1.0.0 stays admitted`, with the hint `pass --accept-loosened to register it anyway (...); the reasons are then kept in its registration` (as built: kept in `next.loosens` and the `registered` record; in run records once step 11 is built) |
| A dependent fails | `stage` | `drawing's fingerprint includes solid's files; drawing failed 2 of 9 known answers against solid 1.4.0. Stage both: --with=drawing and drawing's next version` (as built) |
| Not admitted, or drifted | `stage` | `scale is not admitted for the files on disk; there is nothing to upgrade from. Run invntr admit scale first` |
| Downgrade or same version | `stage` | `scale 1.0.0 is not newer than the admitted 1.0.1; a planned upgrade only goes up. To go back, put the old files in place and run invntr admit scale` |
| A second registration | `stage` | `scale already has a registered upgrade to 1.0.1 (r0041); run invntr upgrade withdraw scale first` |
| A stale or copied registration | `switch` | `scale's registration was made for 1.0.0 (38544dbfe68f); this lab has 1.0.2 admitted now. Withdraw it and stage again` |
| `next` without its journal record | `switch`, `status` | `scale's next version has no registered record in the journal; it was not made by invntr upgrade stage. Withdraw it and stage again` |
| Staged files changed since staging | `switch` | `the staged files of scale no longer match what passed its known answers; withdraw and stage again` |
| Another registry, no pinned key, bad signature | `stage name@version` | `this lab's registry is https://instruments.invntr.dev; ...`, `no signing key is pinned for ...; run invntr registry join first, or stage from a folder`, and `install`'s own signature and fingerprint messages |

---

## 5. Threats

**The baseline today** (read from the code, not run). An MCP agent can change the code under a
name: `invntr_registry_install` with `replace: true` installs any listed version, older ones too,
and admits it (`mcp.rs:667-681`); `invntr_selftest` admits whatever files are on disk. What holds
the line is the lab's own known answers. The admission register guards against drift and against
agents confined to MCP. It is not a wall against a process running as the person.

**Who can register.** No MCP tool registers or switches. An MCP tool with its own refusal class
was weighed and dropped: a registration outlives the session and governs every session on the lab,
which the allowlist's rule already forbids from inside a session (`docs/allowlist.md`: "the agent
inside the session cannot change it"); and an agent that needs a new version can already install
and admit one (the baseline above), so the tool would add a door and no capability. Anything that can run commands or write
files as the lab's user (the person, or an agent with a shell or file tools) can register, exactly
as it can already run `invntr admit` or edit `admissions.json` today. The design adds no power such
an agent lacks. Registrations made through the command leave a journal record, and `switch` refuses
a `next` that has none. A forger must now edit two files consistently; that is a tripwire, not a
lock.

1. **An MCP session works on an instrument that has a `next`.** It cannot create a registration or
   switch. It can make one stale, as it can replace the admitted version today: an install with
   `replace` plus admit changes the entry's `hash`, and `switch` then refuses on `from_hash`. Not
   refused at install time: blocking installs while a `next` exists would protect the registration,
   not the lab, and the switch already says what happened.
2. **A session limited by `--allow` uses it to widen what it runs.** Stopped: the list names
   instruments and staging adds no name; the session cannot stage or switch; with a list,
   `invntr_registry_install` refuses `"registry"` (`mcp.rs:791`). A listed instrument that switches
   to its next version keeps its name, so the list still decides. Staged code sits outside the shelf
   with no name to call. As today, a sandboxed program can read the whole instruments folder
   (`sandbox.rs:326`); the mirror adds nothing callable.
3. **A compromised registry account, or key.** Staging from the registry takes an exact
   `name@version`, never `latest`, whose resolution is not signed (`api.rs:129-133`). The version
   still runs both sets of known answers here and meets the loosening check. A stolen registry
   signing key signs anything; then only the local checks remain, as with `install` today.
4. **Races.** `switch`, `withdraw`, `admit` and `stage` all take the `flock` on `admissions.json`,
   re-read and re-check (rule 6), and write by temp file and rename. Today `save_admissions` is a
   plain write (`lab.rs:200-204`) and `admit` has no lock (`run.rs:749-755`); a reader during the
   write can see a truncated file and fail at `run.rs:77` with no journal record. Files changing
   between the gate and the program's start (`run.rs:50` to `:199`) by a route other than `switch`
   are caught after the run by plan step 4, not prevented. The file-hash cache keys on size,
   modification time and inode (`lab.rs:31-51`); a same-size edit that restores the modification
   time is not seen by a long-running server. Not tested. Plan step 2 adds the change time.

---

## 6. What each reader shows across a switch

Before staging nothing changes. Between staging and the switch only MCP and `upgrade status` show
anything (the staged version); runs still use the old files. The table is what changes for runs
made after the switch.

| Reader | Change |
|---|---|
| Run records | `version` read with the hash (step 2); `source_hash` (step 5); `loosens` when the version was registered with `--accept-loosened` |
| `invntr stale` | the old runs are stale, as today; the reason names the switch: `scale moved from 1.0.0 to 1.0.1 by a planned upgrade (r0041)` |
| Recipes | each step gains `"made_with": {"version", "instrument_hash", "source_hash"}` from its own run (a sweep step from `swept_version`, `swept_instrument_hash`). A step whose version matches but whose `source_hash` differs says `same version, different files`. For instruments whose `hash_files` are compiled programs outside a source package, `source_hash` differs between machines too; the note says so |
| `invntr agree` | lists the versions and fingerprints seen on each side. Within one journal, one version with two fingerprints is two codes, so it says `this lab ran two codes under scale 1.0.0` and pairs only runs of the latest. Across labs it compares `source_hash` where both have it and it does not depend on the machine (scripts, source packages); pack instruments pair by version, as today |
| Published pages | trust entries are keyed by `name@short hash` (`publish.rs:935-941`). Today the old-hash entry gets no version (`publish.rs:344-346` sets it only when the installed files match); it takes it from its runs. A study that spans a switch gets one line: `scale changed version during this study: 1.0.0 (r0004-r0009), then 1.0.1 (r0057-), a planned upgrade (r0041)` |
| MCP | `run_scale`'s description adds `A planned upgrade to 1.0.1 is staged.`; `invntr_instruments` shows `next`; `catalogue_version` adds `next=<hash>` so staging and withdrawing send `list_changed`. `switch` changes the hash, which changes the catalogue as today |
| `crates/view` | reads `admissions.json` itself (`app.rs:55`, `follow.rs:394`); it must ignore `next` and use the shared check (step 1) |
| Registry site | no change |

---

## 7. Designs considered and dropped

1. **Honour the next fingerprint at the gate, by any route, with a date** (the first draft). Kept as
   the optional layer, section 9.
2. **Version ranges in the admission.** A version string is whatever the manifest says; any edit
   that keeps it would pass. It breaks the one-byte rule.
3. **Several admitted hashes with no link to the current one.** A rollback to a version with a
   known bug passes without a word, and nothing says which code is current.
4. **Fix it in recipes only** (`recipe run --admit`). Covers recipes, not sweeps or an agent
   mid-task, and `--admit` admits whatever is on disk.
5. **Versions side by side** (`scale@1.0.0` and `scale@1.0.1` both installed). Best for science,
   but it changes an instrument's identity everywhere (folders, `run_<name>`, allowlists, recipes).
6. **A registry-side "next" announcement.** A stolen author account would schedule code for every
   lab, and the lab still has to run the known answers itself.

---

## 8. Implementation plan

One pull request per step, in this order. Each step that can change a run's outcome has its own
test. Only step 3 needs a Worker deploy; it serves nothing new, so it may deploy before any client
release. Every other step ships in a kernel release.

| # | Step | Files | Test |
|---|---|---|---|
| 1 | **One admission check.** A pure verdict in registry-core (`Admitted`, `NotAdmitted`, `Changed`, `Unhashable`) from an entry and the hash now, wrapped by `Lab::admission`. Used by `run.rs:77`, `sweep.rs:261`, `calibrate.rs:1027`, `recipe.rs:521`, `twin.rs:32`, `mcp.rs:180`, `:201` (compared at `:213`), `:539`, `main.rs:553`, `view.rs:40`, `publish.rs:726`, `crates/view/src/app.rs:55` and `follow.rs:394`. No change in behaviour | those, new `crates/registry-core/src/admission.rs` | `cargo test --workspace` and `tests/e2e.py` unchanged; one unit test per verdict |
| 2 | **Safe writes; version read with the hash.** `flock` plus temp-and-rename for `admissions.json`; `version` from the same read as the hash for every run, sweeps and calibrations included; the change time in the file-hash cache key; the replay message for a refused run gives the refusal | `lab.rs`, `run.rs`, `sweep.rs`, `calibrate.rs` | two `admit`s at once keep both entries; case A again: refused members carry `1.0.1`; a same-size edit with the old modification time is seen by a running MCP server |
| 3 | **The loosening fix, in registry-core.** An added `abs_tol`/`rel_tol` the old case lacked, and an added expectation key that changes `run::check`'s branch (`equals` over `value`, `value` over `min`/`max`), are loosening. Case inputs are compared after the schema's defaults are filled in, so a changed `default` counts. A `hash_files` entry dropped is loosening, unless it names a source file inside the package (that is listed as a change; the file stays in the fingerprint anyway), and so is a `command` whose program is outside the fingerprint (not under `{dir}` and not in `hash_files`): that code escapes admission. Other `command` changes, `timeout_s` and input bounds are listed as changes, not loosening: they change what runs or what is accepted, not what the known answers check | `diff.rs` and its tests; **Worker deploy**. Its other caller, the admin re-judge endpoint (`api.rs:1135`), only clears flags the new rule no longer finds, so a stricter rule clears fewer and adds none | case F: both shapes flagged; a changed default for an input a case leaves out flagged; a dropped program flagged; the existing `diff.rs` tests unchanged |
| 4 | **Rehash after the run.** A run whose fingerprint moved while it ran is `failed`: `the instrument's files changed while it ran (from ... to ...); its readings are not kept` | `run.rs` | e2e section 22: a program that holds (writes `started`, waits for `release`) while the test replaces its files ends `failed`, with no `values`; three cases: an admitted version, a never-admitted version, and before the program reads its files |
| 5 | **`source_hash` in every run record** | `run.rs` | e2e: a script's `source_hash` equals its `instrument_hash`; a source package's equals `invntr admit`'s `source_hash` |
| 6 | **Dropped.** Keeping the admission after a failed in-place admit was tried ([#53](https://github.com/yashodhanmohan/Invntr/pull/53)) and dropped after three reviews: a check before and after the selftest cannot see files swapped in and back out during it (section 2, case D). Case D is solved by step 8. What stays from #53: an error during the selftest (a case that cannot run or be recorded, or files that cannot be fingerprinted at the end) no longer returns before the register is updated; the entry is removed first, as for any failed admit, then the error is returned | `run.rs` | `run::tests::a_selftest_stopped_by_an_error_removes_the_admission`; `tests/e2e.py` unchanged |
| 7 | **Sweeps and calibrations on one version** (`Plan.pin`, rule 10). **Done:** one check in `run::execute`, before the gate; the sweep's and calibration's records already kept the fingerprint (`swept_instrument_hash`, `calibrated_instrument_hash`), so no field was added | `run.rs`, `sweep.rs`, `calibrate.rs`, `tests/e2e.py`, `docs/run-records.md` | `run::tests::a_pinned_run_refuses_files_other_than_the_ones_it_started_on`, `a_calibration_or_sweep_with_no_trial_on_its_first_files_says_to_run_it_again`; e2e section 21: case A again, with the new files admitted and with them never admitted, the members after the edit refused with the one-version message and counted in the sweep's warning; section 25: the same for a calibration's trials. 333 checks; the kernel at `36b049b` fails 10 |
| 8 | **`stage`, `status`, `withdraw`** (issue #54, case D). **Done:** `src/upgrade.rs`, `Plan.upgrade` (`staged_selftest` with `"upgrade": "<id>"`), CLI in `main.rs`, sandbox reads `.invntr-staged/` mirror without links. Users: [docs/upgrades.md](../upgrades.md) | `src/upgrade.rs`, `run.rs`, `main.rs`, `tests/e2e.py`, `docs/upgrades.md` | e2e section 27 (`admissions.json` unchanged, loosening check, dependents via `{dir}/..`, source build, 5 swap routes, mirror control, killed stage, MCP); Mac & Linux CI |
| 9 | **`switch` with leases.** `flock` leases (rule 5), compare-and-swap (rule 6), journal first then rename | `upgrade.rs`, `run.rs`, `sweep.rs`, `calibrate.rs`, `lab.rs`, `tests/e2e.py` | **the issue's test** (section 3). Also: two `switch`es at once give one `switched` record; `withdraw` racing `switch` leaves one outcome, never both records; a lease taken by a call that then fails at `run.rs:161` does not block the switch; a killed sweep's lease does not block; a `next` with no journal record is refused; MCP `invntr_registry_install` of a third version makes the registration stale and `switch` refuses it; both machines |
| 10 | **Registry sources** (`stage name@version`): exact version, pinned key (rule 8), signature and fingerprint checks reused from `install` (`registry.rs:480-499`, `check_package`) | `registry.rs`, `upgrade.rs`, `tests/registry_client.rs` | bad signature, another registry, no pinned key, an older version each refused; case C added to `crates/registry-worker/tests/e2e.py` against a local Worker |
| 11 | **The readers** of section 6 | `recipe.rs`, `twin.rs`, `stale.rs`, `publish.rs`, `mcp.rs`, `docs/allowlist.md`, `docs/known-answers.md` | case E again: the recipe says `same version, different files`, `agree` says `this lab ran two codes under scale 1.0.0` and no disagreement; the page line; the MCP description |

Older kernels on the same lab read `hash` and ignore `next`. Their `admit` rewrites the entry
without `next`, which withdraws it silently; that fails closed. They never see the mirror.

---

## 9. The optional layer: honour the next files on arrival, with a date

**What it adds.** The gate would pass files matching `next.hash` however they arrive, from a
`not_before` time, and the first such run would promote. A person could `git pull` or `rsync` a new
version and keep working without running `switch`, and could set a date in advance without a
process waiting for it.

**What it costs.** Every run becomes a possible writer of `admissions.json`, so promotion needs the
compare-and-swap of finding 2 inside the gate. Review sessions, replays and challenge runs would
promote unless each is excluded (finding 9). An MCP install of the next version before the date
swaps the files and then refuses everything until the date (finding 3): `not_before` would be a
schedule, never a control. Sweeps would still stop when the files arrive. Source packages cannot
arrive this way at all: the archive has no `bin/` (case C). And a planned `git pull` still needs
the person to stage from the future checkout first, which is the moment `switch` would be one more
command.

**Who it serves.** No user today. The owner's two-machine checks copy instrument folders to the
Linux machine with `rsync`, but packs are compiled there and their fingerprints differ by machine,
so a registration made on one machine would not match on the other anyway; each machine stages its
own copy.

**The question for the owner.** Should the gate ever honour a second fingerprint, so a staged
version passes when its files arrive by `git pull` or `rsync` from a set date, without
`invntr upgrade switch`? Recommended: no, not now. The switch alone meets the issue's test, fixes
case D, and keeps every write to the register in one command under one lock. The layer would bring
back finding 2's race in the run path, finding 3's outage and finding 9's review-session writes,
for a user we cannot name today. Its cost if wanted later: a gate verdict `NextHonoured`, promotion
with compare-and-swap in `execute`, sweep and calibration starts, an exclusion for reviews, and a
clear statement that `not_before` is a schedule.

---

## 10. Open decisions for the owner

1. **The optional layer** (section 9). Recommended: do not build it now.
2. **Does a sweep run one version?** Recommended: yes (rule 10). With leases the switch waits for
   it, so this bites only edits made another way. The other answer pools two codes in one statistic.
3. **May a person register a loosening version with `--accept-loosened`?** Recommended: yes, kept
   in every run made with it, after step 3 is in. The case against: a registration outlives the
   moment, so it deserves a higher bar than `invntr admit`, which a person can still use.
4. **Should the kernel ship the default registry's public key?** Recommended: yes, as a list with a
   signed rotation record, in a separate issue; until then registry staging needs a pinned key
   (rule 8). The case against: rotating a built-in key takes a kernel release.
