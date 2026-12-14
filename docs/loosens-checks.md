# When a new version loosens its checks

When a contributor submits a new instrument version, the registry compares it against the prior version (`crates/registry-core/src/diff.rs`, `packages`). If the new version weakens known answers or changes test questions, the PR gets flagged `loosens-checks`. Admin approval is required to merge flagged PRs.

These rules match how grading works in `src/run.rs` and `crates/registry-core/src/`:

- `run::check` and `run::grade` check `equals` first and ignore other bounds when `equals` exists. Otherwise, with numeric `value`, they check `max(abs_tol, rel_tol × |value|)`. Otherwise they check `min` and `max`.
- `crates/registry-core/src/cases.rs` grades refusal cases by exact substring match against `result.json` errors.
- `Instrument::validate` fills omitted top-level inputs from schema `default` values before running.
- `crates/registry-core/src/agreement.rs` governs cross-lab comparison tolerances.

## The table

"Today" refers to the rule before commit `cd78bb8`. "Now" refers to the current rule. `other_changes` flags edits that change execution without weakening assertions.

### One reading in a case's `expect`

| Change | Today | Now | Why |
|---|---|---|---|
| Widened tolerance (`rel_tol` or `abs_tol` increased) | flagged | flagged | More answers pass. |
| Added tolerance that widens `max(abs_tol, rel_tol × \|value\|)` (`abs_tol: 1e9` beside `rel_tol: 1e-9`) | **missed** | flagged | Grader uses the wider bound. |
| Added tolerance that stays inside existing gap (`abs_tol: 1e-12` beside `rel_tol: 1e-9` on `6`) | not flagged | not flagged | Identical pass region. |
| Tolerance switched in kind or dropped | flagged | flagged | Alerts reviewer to inspect tolerance changes. |
| Narrowed tolerance | not flagged | not flagged | Fewer answers pass. |
| Changed or removed `value`, `equals`, `min`, or `max` | flagged | flagged | Changed ground truth requires source review. |
| Added `equals` beside `value`, `min`, or `max` | **missed** | flagged | `equals` shadows numeric bounds. |
| Added `value` beside `min`/`max` | **missed** | flagged | `value` shadows `min`/`max`. |
| Added `min`/`max` alongside `min`/`max` | not flagged | not flagged | Fewer answers pass. |
| Added `min`/`max` beside `value` or `equals` | not flagged | not flagged | Grader ignores unused bounds. |
| Dropped reading from `expect` | flagged | flagged | Assertion removed. |
| Added reading to `expect` | not flagged | not flagged | Extra check added. |

### A case

| Change | Today | Now | Why |
|---|---|---|---|
| Case removed | flagged | flagged | Known answer deleted. |
| Case renamed with identical filled inputs and expectations | not flagged | not flagged | Recorded under `renamed_selftests`. |
| Case added | not flagged | not flagged | Extra test added. |
| Written case inputs modified | flagged | flagged | Test question changed. |
| Omitted input's schema `default` changed | **missed** | flagged | Program receives different resolved inputs. |
| New schema input with `default` added | not flagged | other change | Old cases must still return the same answer. Listed per input. |
| Schema input or `default` used by a case removed | **missed** | flagged | Resolved test inputs changed. |
| `expect_refusal` text modified | flagged | flagged | Refusal check changed. |
| Refusal case converted to reading case, or reverse | flagged | flagged | Test mode changed. |
| Renamed case with modified resolved inputs | **missed** | flagged | Question changed under a new name. |

### How two labs agree (`replay_rel_tol`, `agreement`)

| Change | Today | Now | Why |
|---|---|---|---|
| Agreement tolerances (`replay_rel_tol`, `rel_tol`, `abs_tol`, `near_zero`) widened or added | flagged | flagged | Labs can diverge further and still agree. |
| Agreement tolerances narrowed or removed | not flagged | not flagged | Agreement becomes stricter. |

### The code that runs

| Change | Today | Now | Why |
|---|---|---|---|
| Dropped external `hash_files` path (`{dir}/bin/…`, `{dir}/../…`) | **missed** | flagged | Changing that file no longer revokes admission. |
| Dropped internal source `hash_files` entry | not flagged | other change | Internal files remain hashed automatically. |
| Added unhashed code path in `command` (outside `{dir}/`, `..`, bare scripts, unhashed `bin/`, `python3 -m`) | **missed** | flagged | Unhashed code escapes admission. First command under `{dir}/bin/` hashes automatically if `hash_files` names no binary. |
| Other `command` edits or added `hash_files` | not flagged | other change | Code changed; selftests still validate results. |

### What the kernel accepts and how long it waits

| Change | Today | Now | Why |
|---|---|---|---|
| `timeout_s` changed | not flagged | other change | Runtime budget changed; assertions stay identical. |
| Input schema `minimum`, `maximum`, `enum`, `type`, `required`, or fields changed | not flagged | other change | Input validation changed; selftests still must pass. |
| Unused input `default` changed | not flagged | other change | No known-answer input changed. |
| Input or output `unit` changed | not flagged | other change | Values match, but meaning and challenge nudges change. |

Ignored metadata fields: `summary`, `description`, `outputs` beyond `unit`, `estimate_s`, `version`, `license`, `runtime_tier`, `solver`, and `determinism_class`.

## Notes

- **Volunteer challenge nudges** (`crates/registry-core/src/challenge.rs`) vary numeric case inputs by 8% inside `[minimum, maximum]`. Changing a number field to non-numeric, adding `enum`, or switching units to degrees disables nudging (`other_changes`).
- **File paths in case inputs.** None of the 116 shelf instruments puts file names (`{dir}`, `.csv`, `.json`, `.pdb`) in selftest inputs. The diff rule does not inspect file-path inputs yet.
- The diff inspects manifests only, so `POST /v1/admin/reflag` matches `invntr registry submit` results.

## A new input with a default

Adding a new input with a `default` alters filled inputs across existing cases. The diff lists it under `other_changes` rather than flagging `loosens-checks`. Old cases still test the same expected answers, and flagging every new option creates reviewer noise. Changing or removing an existing `default` still raises `loosens-checks`.

We measured this across repository history (153 consecutive `instrument.json` pairs for 116 instruments). The old rule flagged 11 pairs. This rule flags 16 pairs and keeps all 11 prior flags. It newly caught five pairs. Two altered defaults (`fit` `0.2.1` to `0.3.0`, `molecule3d` `0.1.0` to `0.2.0`). Three removed defaults (`arm` `0.1.1` to `0.2.0`, `circuit` `0.1.1` to `0.2.0`, `spectrum_clean` `0.1.1` to `0.2.0`). Three pairs added defaults (`fit` `0.3.0` to `0.3.1`, `hypothesis_test` `0.1.2` to `0.2.0`, `plot` `0.2.1` to `0.2.2`) and stayed unflagged. We did not check registry listing status for those pairs.

## Where the rule runs, and when the new one takes effect

- **Registry Worker** (`crates/registry-worker`) runs the diff in `submit` and `reflag`. The live Worker runs the old rule until deployed.
- **`invntr registry submit --dry-run`** checks package validity without diffing prior versions.
- `reflag` removes cleared flags on open PRs without adding new flags retroactively.
