# When a new version loosens its checks

When a new version of an instrument is submitted, the registry compares it with the version before
(`crates/registry-core/src/diff.rs`, `packages`). If the new version makes a known answer weaker, or
makes a case ask an easier or a different question, the pull request is flagged `loosens-checks`,
and only an admin can merge it. Correcting a wrong known answer is fine; it goes through that path,
with its source.

The rule below is derived from how a case is graded, not from the diff code:

- `run::check` and `run::grade` in `src/run.rs` grade a reading. `equals` is tried first; if it is
  there, nothing else in that reading counts. Otherwise the reading must be a number. If `value` is
  a number, the reading passes when it is within `max(abs_tol, rel_tol × |value|)` of it, and `min`
  and `max` are not read. Otherwise `min` and `max` bound it (neither given: any number passes).
- `crates/registry-core/src/cases.rs` grades a refusal case: the instrument itself must refuse, and
  its error must contain the expected text.
- `Instrument::validate` in `src/instrument.rs` fills each top-level input a case leaves out from
  the schema's `default`, before the program runs. So the question a case asks is its inputs **after**
  the defaults are filled in.
- `crates/registry-core/src/agreement.rs` says when two labs' readings agree.

## The table

"Today" is the rule before this change (commit `cd78bb8`). "Now" is the rule in this file.
"Other change" means the diff lists it under `other_changes`, without the flag: it changes what runs
or what is accepted, not what the known answers check.

### One reading in a case's `expect`

| Change | Today | Now | Why |
|---|---|---|---|
| A tolerance widened (`rel_tol` or `abs_tol` larger) | flagged | flagged | more answers pass |
| A tolerance added that the old reading lacked, and the allowed gap `max(abs_tol, rel_tol × \|value\|)` grows (`abs_tol: 1e9` beside `rel_tol: 1e-9`) | **missed** | flagged | the grader takes the wider of the two |
| A tolerance added that does not grow the allowed gap (`abs_tol: 1e-12` beside `rel_tol: 1e-9` on 6) | not flagged | not flagged | the same answers pass |
| A tolerance changed in kind (`rel_tol` dropped, `abs_tol` added) or dropped | flagged | flagged | kept as before. Even when the gap does not grow, a moved tolerance is worth a reviewer's minute |
| A tolerance made smaller | not flagged | not flagged | fewer answers pass |
| `value`, `equals`, `min` or `max` changed or removed | flagged | flagged | a changed known answer needs its source, even when the new range is narrower |
| `equals` added beside `value`, `min` or `max` | **missed** | flagged | `equals` is read first, so the old check no longer runs |
| `value` added beside `min`/`max` | **missed** | flagged | `value` is read before `min`/`max`, so the bounds no longer apply |
| `min` or `max` added to a reading checked by `min`/`max` | not flagged | not flagged | fewer answers pass |
| `min` or `max` added beside `value` or `equals` | not flagged | not flagged | the grader never reads it; nothing changes |
| A reading dropped from `expect` | flagged | flagged | it is no longer checked |
| A reading added to `expect` | not flagged | not flagged | one more check |

### A case

| Change | Today | Now | Why |
|---|---|---|---|
| A case removed | flagged | flagged | a known answer is gone |
| A case renamed, with the same inputs (as written and after defaults) and the same expectations | not flagged | not flagged | the same check under a new label; listed under `renamed_selftests` |
| A case added | not flagged | not flagged | one more check |
| A case's inputs changed as written, including writing out a default | flagged | flagged | kept as before; a different question |
| The same inputs as written, but a `default` the case relies on changed | **missed** | flagged | the program gets other inputs: the case asks a different question with the same answer |
| The same inputs as written, but the case now also gets a new input's `default` | not flagged | other change | not a loosening by itself: the case must still give the same known answer within the same gap. Listed once per new input, with the number of cases that now get it. See "A new input with a default" below |
| The same inputs as written, but an input the case got by default was removed from the schema, or lost its `default` | **missed** | flagged | as above |
| A refusal case: its expected text changed | flagged | flagged | kept as before, even when the new text is longer |
| A refusal case turned into a reading case, or the reverse | flagged | flagged | a different check |
| A renamed case whose filled-in inputs changed | **missed** | flagged | the same as a changed default, under a new name |

### How two labs agree (`replay_rel_tol`, `agreement`)

| Change | Today | Now | Why |
|---|---|---|---|
| `replay_rel_tol` widened; a reading's own `rel_tol` or `abs_tol` added or widened; a `near_zero` band added or widened | flagged | flagged | labs that differ more now agree |
| Any of those narrowed or removed | not flagged | not flagged | labs must agree more closely |

### The code that runs

| Change | Today | Now | Why |
|---|---|---|---|
| A `hash_files` entry dropped that names something outside the package's own source (`{dir}/bin/…`, `{dir}/../…`) | **missed** | flagged | that program is no longer part of the fingerprint, so changing it no longer revokes admission |
| A `hash_files` entry dropped that names a source file inside the package | not flagged | other change | the file is in the fingerprint anyway |
| A `command` entry that runs code outside the fingerprint, new in this version: a path not under `{dir}/` or reaching out with `..`, a script named without `{dir}/` (`run.py`), a program under `{dir}/bin/` that the kernel does not hash, or `python3 -m <module>`; and not in `hash_files` | **missed** | flagged | that code escapes admission. The command's own program under `{dir}/bin/` counts as hashed when `hash_files` names no built program, because the kernel then hashes it |
| Any other `command` change, or a `hash_files` entry added | not flagged | other change | what runs changed; the known answers still decide admission |

### What the kernel accepts and how long it waits

| Change | Today | Now | Why |
|---|---|---|---|
| `timeout_s` raised or lowered | not flagged | other change | a slow program has longer to pass, but what it must output is the same |
| An input's `minimum`, `maximum`, `enum`, `type` or `required` changed, or an input added or removed | not flagged | other change | it changes which inputs the kernel refuses before the program runs, not what a case checks. A case whose inputs fall outside the new limits fails admission |
| An input's `default` changed when no case relies on it | not flagged | other change | no case asks a different question |
| An input's or an output's `unit` changed | not flagged | other change | the number in the case and the reading are the same; what they mean changed, and so does how volunteers' secret inputs are made |

Not a check, not listed: `summary`, `description`, `outputs` other than `unit`, `estimate_s`,
`version`, `license`, `runtime_tier`, `solver`, `determinism_class`. The kernel does not read the
last three when it grades or runs.

## Notes

- **Secret inputs for volunteers** (`crates/registry-core/src/challenge.rs`) are a case's numbers
  nudged by up to 8 %, kept inside `minimum`/`maximum`. An input whose `type` stops being
  `"number"`, gains an `enum`, or becomes an angle in degrees is no longer nudged. That weakens the
  volunteer check, not the known answers, so it is an "other change", not a flag.
- **Case inputs that name files** inside the package would let a changed data file change a case's
  question without changing its inputs. None of the 116 manifests on the shelf has `{dir}` or a
  `.csv`, `.json` or `.pdb` file name in a case's inputs today; the rule does not look for it.
- The rule reads only the two manifests, so the registry's admin re-judge endpoint
  (`POST /v1/admin/reflag`), which passes no files, gives the same answer as a submit.

## A new input with a default

A new input with a default changes every old case's filled-in inputs. It is **listed as an other
change, not flagged**. The reason: the old cases must still give the same known answers within the
same gaps, so the checks are no weaker; and a flag raised by every version that adds an option
would soon be read as noise. A reviewer still sees it: one line per new input, with its default and
how many cases now get it. A **changed** default, or one **removed**, is different and is flagged:
there the same case asks the program a different question than the one its answer was cited for.

Measured over this repository's history (every consecutive pair of committed `instrument.json`
files, 153 pairs over 116 instruments): the earlier rule flagged 11, this one flags 16, and none
that was flagged is unflagged. Of the 5 newly flagged pairs, 2 changed a default that cases rely on
(`fit` 0.2.1 to 0.3.0, `molecule3d` 0.1.0 to 0.2.0) and 3 removed an input or a default that cases
got (`arm` 0.1.1 to 0.2.0, `circuit` 0.1.1 to 0.2.0, `spectrum_clean` 0.1.1 to 0.2.0). Three more
pairs only added an input with a default (`fit` 0.3.0 to 0.3.1, `hypothesis_test` 0.1.2 to 0.2.0,
`plot` 0.2.1 to 0.2.2); they are listed, not flagged. Whether each of these versions was ever
listed on the registry was not checked.

## Where the rule runs, and when the new one takes effect

- **The registry Worker** (`crates/registry-worker`) runs it when a pull request is submitted
  (`api.rs`, `submit`) and when an admin has flags judged again (`api.rs`, `reflag`). The Worker gets
  the new rule only when it is rebuilt and deployed. Until then the live registry uses the old rule:
  a submitter's pull request is flagged, or not, by the table's "Today" column.
- **`invntr registry submit --dry-run`** does not compare with the version before at all (it checks
  the package rules and prints the fingerprint). So no submitter sees the new rule before the Worker
  is deployed.
- `reflag` only clears flags the current rule no longer finds. A stricter rule clears fewer and
  never adds one: pull requests listed before the deploy keep the flags they got then.
