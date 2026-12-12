# What the MCP server records, and what its results carry

This is about `invntr mcp` as built from `main`. The released 0.2.3 binary does not have the
catalogue version, the next step or the counters below.

## In every result: the catalogue version

Every reply's `result` has `_meta["invntr.dev/catalogue_version"]`: `tools/list`, every
`tools/call` (refusals included), `initialize` and `ping`.

It is 16 hex digits, made from the lab's instruments as a client sees them: each instrument's name,
the hash of its files, and whether its admission matches those files; and each broken folder. So it
**changes** when an instrument is added, removed or edited, when one is admitted, when an edit
revokes an admission, and when a folder breaks or is fixed. It **does not change** for runs,
studies, or a selftest that admits the same files again. A server started with an allowlist
(`--allow`, [allowlist.md](allowlist.md)) folds the list into the value, so sessions with different
lists on one lab see different versions; without a list the value is computed exactly as before.

A client that keeps an old tool list can compare the value it had at `tools/list` with the value
on any later result. A different value means its list may be behind: list again. The server also
sends `notifications/tools/list_changed` whenever the value changes (before this, an admission
alone did not send it).

`_meta` is where MCP lets a server add its own fields. A script reading raw results sees it.
Whether an AI client shows `_meta` to its model is up to the client; we have not tested any.

## In every error result: the next step

When a tool call fails (`isError: true`), the result says what to call next, as data:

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

The text body (a JSON object) keeps every field it had (`error`, `hint`, `status`, and
`next_tool` where it was before) and gains the same `next_step` and `catalogue_version`, for
clients that only pass the text on to their model. `next_tool` is the older field; follow
`next_step`.

A script follows it like this: call `next_step.tool` with `next_step.arguments`; if there is a
`then`, make that call next (it is the original call). `tests/e2e.py` section 16 does exactly
this and gets the answer each time.

| What went wrong | `error_class` | `next_step` |
|---|---|---|
| No tool by that name | `unknown_target` | `invntr_instruments` `{}` |
| No instrument by that name | `unknown_target` | `invntr_registry_install` `{"name": ..., "admit": true}` (in a blind review: `invntr_instruments`) |
| Instrument never admitted | `not_allowed` | `invntr_selftest` `{"instrument": ...}`, then the original call |
| Instrument edited since admission (revoked) | `not_allowed` | the same |
| Inputs beside `instrument` in `invntr_run` | `invalid_input` | the same call with them moved inside `inputs` (when that is all that was wrong) |
| `{"inputs": {...}}` sent to `run_<name>` | `invalid_input` | the same inputs through `invntr_run` |
| Inputs that fail the instrument's schema | `invalid_input` | `invntr_instruments` `{"instrument": ...}`: that instrument's current schema only |
| A required argument missing | `invalid_input` | the same tool and arguments, with `"needs": ["<argument>"]` |
| A run id the journal does not have | `invalid_input` | `invntr_journal` `{}` |
| A unit mismatch in a reference | `invalid_input` | `invntr_instruments` `{"instrument": ...}`; the error says what to write |
| Outside a blind review's scope | `not_allowed` | `invntr_instruments` `{}` (the instruments the review may use) |
| Past a blind review's budget | `not_allowed` | `invntr_budget` `{}` |
| An instrument off the session's allowlist (`--allow`, [allowlist.md](allowlist.md)) | `not_allowed` | `invntr_instruments` `{}`: it marks each instrument `callable` |
| `invntr_registry_search` with `full: true` and a name the registry does not have exactly | `unknown_target` | `invntr_registry_search` `{"query": ...}` without `full` |
| The instrument ran and failed | `execution_error` | `invntr_show` `{"run": ...}` |
| Anything else that failed | `execution_error` | `invntr_instruments` |

In a blind review every next step is a tool the reviewer has (a unit test checks this).

An unknown tool is still an error *result* (`isError: true`), as it always was here, so a model
sees it. The newest MCP specification (2026-07-28) calls an unknown tool a protocol error instead;
we kept the result because clients and tests read it.

## The telemetry file

The server appends one JSON line per request to `mcp_telemetry.jsonl` in the lab folder.

**Sizes.** `reply_bytes` is exact: the length in bytes of the reply line the server wrote to
stdout, without its newline. That is what the client reads. `est_tokens` is **an estimate, not a
count**: `reply_bytes / 4`, rounded up. No tokenizer is run; real token counts depend on the model.
Every row says so in `est_tokens_rule`.

**`tools_list` rows:** `reply_bytes`, `schema_bytes` (`{"tools": [...]}` alone, as 0.2.3 measured it),
`tools_count`, `installed_instruments`, `inline_instruments`, `collapsed` (true when the list
left out `run_<name>` tools because of `--max-inline-tools`), `max_inline_tools`, `schemas`,
`catalogue_version`, `review_mode`, `pid`, `ts`. With an allowlist, also `allowlist` (how many
names it has) and `allowlisted_installed` (how many of them are installed).

**`tool_call` rows (success) and `tool_error` rows (failure):** `tool`, `instrument` (when the
call was about one), `reply_bytes`, `est_tokens`, `schemas` (how many instruments' input schemas
the reply carries: `invntr_instruments` one per instrument listed; `invntr_registry_search` one per
whole record asked for with `full: true`, none for its short forms), `catalogue_version`,
`review_mode`, `pid`, `ts`. A registry search also records `query` and `results` (how many records
came back). A `tool_error` row adds `error_class`, `reason`, `category` (the older class names,
kept), `error` and `next_step_tool` (the tool `next_step` names).

Rows written by 0.2.3 and earlier only have `tools_list` and `tool_error` events, without these
fields.

## Four failure counts, kept apart

An outside reviewer asked for these four to be counted separately (issue 9), because adding them up
hides what went wrong:

1. **Discovery found no suitable candidate.** The server sees registry searches and how many
   records each returned (`results`). It counts searches that returned nothing. Whether the
   records returned were *suitable* only a harness that knows the task can judge.
2. **The agent picked the wrong candidate.** The server cannot know this: a call to the wrong
   instrument looks like any other call. Every row records the tool and the instrument, so a test
   harness that knows which instrument a task needs can compare. **Not counted by the server.**
3. **A well-formed call was refused because it is not allowed.** `error_class: "not_allowed"`:
   the instrument was never admitted (`reason: not_admitted`), was edited since or is a next version
   that failed its selftest (`revoked`: the lab admitted other files), a
   blind review's limits (`review_scope`, `review_budget`), or it is off the session's allowlist
   (`outside_allowlist`, on `main`; see [allowlist.md](allowlist.md)). The last one is the case the
   reviewer described: a well-formed call to an instrument this task may not use. It is counted on
   its own as well (`3_not_allowed_outside_allowlist`), so it is never mixed with "not admitted yet".
4. **The inputs failed validation.** `error_class: "invalid_input"`: `invalid_inputs`,
   `unit_mismatch`, `stray_arguments`, `missing_argument`, `unknown_run`.

Two more classes sit outside the four: `unknown_target` (a tool or instrument the lab does not
have) and `execution_error` (it ran and failed, or anything else).

How a failure is sorted: the places that refuse a call return a typed refusal (`src/refusal.rs`),
and run records are sorted by their `status` (`refused`, `invalid`, `failed`). A few argument
checks inside sweep, calibration and publish specs are still sorted by their message (`pass "…"`);
anything not recognised is `execution_error`, never guessed into one of the four.

## Counting them

```sh
python3 tools/telemetry_summary.py lab/mcp_telemetry.jsonl          # plain text
python3 tools/telemetry_summary.py lab/mcp_telemetry.jsonl --json   # for a harness
```

It prints the four counts (2 as "not counted here"), the other two classes, each reason, the sizes
of tool lists and of replies that carried schemas, and how many calls went to each tool and
instrument. It reads files from older kernels too, and counts their errors as "unclassified".

The task set and the harness that compares the same tasks with every schema listed and with
`--max-inline-tools` are in [bench/selection](../bench/selection/README.md). It counts "wrong
candidate" (count 2) from the rows' tool and instrument, and "no suitable candidate" (count 1) from
the search results it received. What is **not done yet**: a run with a real model, so there are no
model results.
