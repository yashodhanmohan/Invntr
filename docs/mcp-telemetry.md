# What the MCP server records, and what its results carry

These response fields and telemetry counters ship in 0.2.4. Earlier `0.2.3` releases omit catalogue versions, structured next steps, and detailed counters.

## In every result: the catalogue version

Every MCP result carries `_meta["invntr.dev/catalogue_version"]`: `tools/list`, `tools/call` (errors included), `initialize`, and `ping`.

This 16-hex-digit hash covers each instrument's name, fingerprint, admission match, and broken folders. It changes when instruments are added, edited, admitted, revoked, or broken. It stays constant during runs, studies, or repeated selftests on unchanged files. With `--allow` ([allowlist.md](allowlist.md)), sessions with distinct allowlists receive distinct hashes.

Clients can compare the latest catalogue version against `tools/list` to detect stale tool lists. The server also pushes `notifications/tools/list_changed` whenever the catalogue hash changes, including after admissions.

MCP defines `_meta` for custom protocol fields. Raw scripts see it; whether specific AI clients forward `_meta` to models is untested.

## In every error result: the next step

Failed tool calls (`isError: true`) return structured recovery guidance:

```json
"_meta": {
  "invntr.dev/catalogue_version": "6f1c0e0d2a9b4c11",
  "invntr.dev/error_class": "not_allowed",
  "invntr.dev/next_step": {
    "tool": "invntr_selftest",
    "arguments": {"instrument": "k07"},
    "why": "the instrument's files changed since it passed its selftest: run the selftest again, then make the call again",
    "then": {"tool": "run_k07", "arguments": {"x": 2}}
  }
}
```

The JSON text payload keeps `error`, `hint`, `status`, and `next_tool`, and adds `next_step` and `catalogue_version` for text-only clients. Follow `next_step` rather than the legacy `next_tool`.

Call `next_step.tool` with `next_step.arguments`. If `next_step.then` exists, retry that call afterward. Section 16 of `tests/e2e.py` executes this loop and recovers automatically.

| Failure condition | `error_class` | `next_step` |
|---|---|---|
| Unknown tool name | `unknown_target` | `invntr_instruments` `{}` |
| Missing instrument | `unknown_target` | `invntr_registry_install` `{"name": ..., "admit": true}` (review mode: `invntr_instruments`) |
| Instrument not admitted | `not_allowed` | `invntr_selftest` `{"instrument": ...}`, then original call |
| Admitted files modified | `not_allowed` | `invntr_selftest` `{"instrument": ...}`, then original call |
| Flat inputs on `invntr_run` | `invalid_input` | Retry with fields moved inside `inputs` |
| Wrapped `inputs` on `run_<name>` | `invalid_input` | Retry via `invntr_run` |
| Schema validation error | `invalid_input` | `invntr_instruments` `{"instrument": ...}` |
| Missing required argument | `invalid_input` | Same tool and args with `"needs": [...]` |
| Unknown run ID | `invalid_input` | `invntr_journal` `{}` |
| Reference unit mismatch | `invalid_input` | `invntr_instruments` `{"instrument": ...}` |
| Outside blind review scope | `not_allowed` | `invntr_instruments` `{}` |
| Past blind review budget | `not_allowed` | `invntr_budget` `{}` |
| Off session allowlist | `not_allowed` | `invntr_instruments` `{}` (shows `callable`) |
| Exact `full: true` registry search miss | `unknown_target` | `invntr_registry_search` without `full` |
| Instrument run failed | `execution_error` | `invntr_show` `{"run": ...}` |
| Other runtime failure | `execution_error` | `invntr_instruments` |

Unit tests confirm that every blind-review `next_step` names a tool permitted in that review.

Unknown tool names return `isError: true` tool results rather than JSON-RPC protocol errors (unlike MCP spec 2026-07-28) so models inspect and recover from them.

## The telemetry file

The server appends one JSON line per MCP request to `mcp_telemetry.jsonl` inside the lab folder.

**Sizes.** `reply_bytes` records the exact newline-stripped UTF-8 byte length sent to stdout. `est_tokens` divides `reply_bytes` by 4, rounded up. No model tokenizer runs here; `est_tokens_rule` states this formula explicitly.

**`tools_list` rows:** `reply_bytes`, `schema_bytes`, `tools_count`, `installed_instruments`, `inline_instruments`, `collapsed`, `max_inline_tools`, `schemas`, `catalogue_version`, `review_mode`, `pid`, and `ts`. Allowlisted sessions add `allowlist` and `allowlisted_installed` counts.

**`tool_call` and `tool_error` rows:** `tool`, `instrument`, `reply_bytes`, `est_tokens`, `schemas`, `catalogue_version`, `review_mode`, `pid`, and `ts`. Registry searches add `query` and `results`. Error rows add `error_class`, `reason`, `category`, `error`, and `next_step_tool`.

Rows from `0.2.3` and earlier log only basic `tools_list` and `tool_error` records without these fields.

## Four failure counts, kept apart

Following outside review feedback (issue #9), telemetry separates four distinct failure modes:

1. **Discovery found no candidate.** Counts `invntr_registry_search` calls returning zero results (`results == 0`). Suitability of non-empty hits requires task ground truth.
2. **Agent picked the wrong candidate.** Every call logs `tool` and `instrument`. Test harnesses score wrong picks offline; the server **cannot judge task intent**.
3. **Valid call refused by policy (`error_class: "not_allowed"`).** Separates `not_admitted`, `revoked`, `review_scope`, `review_budget`, and `outside_allowlist`. `outside_allowlist` counts separately under `3_not_allowed_outside_allowlist`.
4. **Inputs failed validation (`error_class: "invalid_input"`).** Covers `invalid_inputs`, `unit_mismatch`, `stray_arguments`, `missing_argument`, and `unknown_run`.

Remaining errors map to `unknown_target` or `execution_error`. Typed refusals in `src/refusal.rs` and run status codes classify errors deterministically without guessing.

## Counting them

```sh
python3 tools/telemetry_summary.py lab/mcp_telemetry.jsonl
python3 tools/telemetry_summary.py lab/mcp_telemetry.jsonl --json
```

The summary script reports failure counts, tool-list sizes, schema payload sizes, and call counts per instrument. Legacy `0.2.3` errors appear under `"unclassified"`.

The selection benchmark harness lives in [bench/selection](../bench/selection/README.md). Live LLM runs remain **not done yet**.
