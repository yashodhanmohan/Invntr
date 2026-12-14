# Known answers: readings, and refusals

An instrument runs only after passing its `selftest` list in `instrument.json`. Each case checks either expected readings or an expected refusal.

## A case with readings

```json
{"name": "$\\sqrt{4} = 2$", "inputs": {"x": 4}, "expect": {"y": {"value": 2, "rel_tol": 0}}}
```

The instrument must return values, and each checked reading must match `{value, rel_tol and/or abs_tol}`, `{min, max}`, or `{equals}`.

## A case that expects a refusal

**Added in 0.2.4 (not in 0.2.3).** Older `0.2.3` kernels cannot parse `expect_refusal` cases.

```json
{"name": "a negative number has no real root", "inputs": {"x": -1}, "expect_refusal": "x must be zero or positive"}
```

The instrument must refuse these inputs, and its error message must contain the given substring. Use refusal cases to verify domain limits such as degenerate geometry or out-of-range inputs.

Both the kernel (`invntr admit`) and the registry (`crates/registry-core/src/cases.rs`) enforce the same rules:

- **Only the instrument's own refusal passes.** The instrument must write `{"error": "..."}` to `result.json` (`error_source: "instrument"`). Timeouts, crashes, kernel schema rejections, or mid-run file swaps (`error_source: "files_changed"`) never pass a refusal case. Process exit codes do not override a valid `result.json` refusal.
- **Exact case-sensitive substring match.** Returned errors with different text fail. Returning normal values instead of an error also fails.
- **Minimum 8 characters.** `expect_refusal` strings must contain at least 8 characters.
- **One expectation type per case.** A case uses `expect` or `expect_refusal`, never both.
- **At least one reading case.** Instruments cannot pass admission with refusal cases alone.

Write expected refusal text from the instrument's specification before running code.

### Where refusal cases go

| Reader | Behaviour with a refusal case |
|---|---|
| `invntr admit`, `invntr_selftest` | Executes and grades as above; output includes `expect_refusal` and actual error text. |
| `invntr publish` | Receipt re-grades the journalled refusal outcome. |
| `invntr challenge` and registry challenge jobs | Skips refusal cases when nudging inputs by 8%; drawing for reading cases stays unchanged. |
| `invntr registry submit` | Validates all refusal rules in `registry-core`. |
| Registry diff (`loosens-checks`) | Flags edits that change `expect_refusal` or convert it into readings; allows renaming `name`. |
| Registry search records | Emits `"refuses": "<text>"` alongside the case name. |
| Volunteer checks and votes | Reports one explicit verdict per case (see below). |
| `invntr agree` | Treats matching refusal verdicts as agreement without comparing wording. |

### What a volunteer check reports (added in 0.2.4)

Volunteer checks send one outcome per case, and the registry counts a check only when every verdict is `"ok"`. Previously, `status` mirrored the raw run status. Now `status` reports the case verdict:

- `"ok"`: the case matched its readings, or refused with the expected text (`values` holds `{"refusal": "<expected text>"}`). Storing the manifest substring lets cross-platform verifiers agree even if paths or numbers inside full error strings differ.
- `"wrong_answer"`: the instrument ran and returned readings outside tolerances.
- `"not_refused"`: a refusal case returned readings instead of refusing.
- otherwise the run status (`"failed"`, `"refused"`, `"invalid"`, `"not run"`).

Reports also keep `run_status`. Unit tests (`registry::tests::a_check_reports_each_cases_verdict`) and stand-in registry tests (`tests/registry_client.rs`) verify full job flows on macOS. **Not tested** against the live Worker deployment.

## Kernels that do not know `expect_refusal`

Manifests currently carry no `"min_invntr_version"` field. Older `0.2.3` kernels ignore unknown top-level keys and reject cases lacking `expect`:

```text
$ invntr admit sqrtr          # 0.2.3
[1/1] admitting sqrtr... FAIL (0.0s): sqrtr: selftest case "a negative number has no real root" has no "expect"; a case that only checks the program exits is not a test
$ invntr registry submit instruments/sqrtr --dry-run      # 0.2.3
invntr: selftest case 2 has no expect (a case that only checks the program exits proves nothing: give expected readings with tolerances)
```

From `0.2.3` source (not run on a live package): `invntr registry install` and volunteer checks fail before running anything. They admit or verify nothing wrongly, though the error blames a missing `expect`.

In `0.2.4`, any unknown `expect*` key (for example `expect_warning`) fails with `"uses \"expect_warning\", a kind of known answer this version of Invntr does not know"`. Keep `expect_refusal` cases off the public registry until `0.2.4` rolls out to verifiers.
