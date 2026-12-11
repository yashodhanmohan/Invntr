# A tool admitted while the client is connected: an interop test plan

This plan checks one thing end to end: **when an MCP server gains a tool mid-session, can a client
still reach it, and does a tool that was taken away stay taken away?** It covers clients that act on
`notifications/tools/list_changed` and clients that never do.

You can run it with no install of Invntr. Everything here is Python's standard library:

- [`mock_server.py`](mock_server.py): a small MCP server that behaves as this plan says.
- [`check.py`](check.py): a scripted client that runs every step and prints pass or fail per step.
- [`transcript.jsonl`](transcript.jsonl): every message of one run against the mock, to read
  without running anything.

Run it against your own server to compare designs. Each step says whether it is about **the
protocol** (any server whose tool list changes should pass it) or about **Invntr's design** (two
stable tools that never change name). A server without stable tools is expected to fail the design
steps; that is a difference in design, not a fault.

## The world the steps assume

The server is MCP over stdio, newline-delimited JSON-RPC 2.0, protocol version `2025-06-18`.

| Tool | What it does | Input | Reading |
|---|---|---|---|
| `run_k01` | y = 1 x | `x` (number, default 1) | `y` |
| `run_k02` | y = 2 x | `x` | `y` |
| `run_k03` | y = 3 t | `t` | `y` (it takes `t`, so "another tool's inputs" exist) |
| `run_k04` | y = 4 x, **admitted only after the session starts** | `x` | `y` |
| `invntr_instruments` | lists every instrument and whether it may run now | `instrument` (optional) | |
| `invntr_run` | runs any admitted instrument by name | `instrument`, `inputs` | `y` |

The last two are Invntr's **stable tools**: they are in every tool list and never change name.

Three things happen **outside** the session, the way another process changes a server's world.
The plan calls them hooks:

| Hook | Meaning |
|---|---|
| `admit` | `k04` becomes available. The server sees it at the latest by the client's next request. |
| `revoke` | `k02` must no longer run. |
| `runs` | prints a counter that goes up whenever a tool's program really runs, and never on a refusal. This is how "nothing ran" is measured, not assumed. |

A reading `y` is found in `structuredContent.y`, `structuredContent.values.y`, or the text content
read as JSON (`y` or `values.y`). "Refused" means a JSON-RPC error, or a result with
`isError: true`. "Names the next tool" means an `isError` result whose text names another tool
from the list the client holds: the text is what a model reads.

## Part A: a client that never lists its tools again

Start the server fresh. The client sends `initialize`, then `notifications/initialized`.

| Step | Kind | The client sends | Expected |
|---|---|---|---|
| A1 | protocol | `initialize` | `capabilities.tools.listChanged` is `true`. |
| A2 | protocol | `tools/list`, and keeps the answer | Contains `run_k01`, `run_k02`, `run_k03`; not `run_k04`. No notification yet. The mock's list is exactly `run_k01, run_k02, run_k03, invntr_instruments, invntr_run`. |
| A3 | design | (reads its kept list) | `invntr_instruments` and `invntr_run` are in it. |
| A4 | protocol | `tools/call run_k01 {x: 3}` | `y = 3`; the `runs` counter goes up. This proves the probe works before it is trusted. |
| | | **hook `admit`** | |
| A5 | protocol | `tools/call run_k02 {x: 3}` (from the kept list) | `y = 6`, and `notifications/tools/list_changed` arrives (before the reply, or within a short wait). The client ignores it. |
| A6 | design | `tools/call invntr_instruments {}` | The text names `k04`. The client found the new tool without listing again. |
| A7 | design | `tools/call invntr_run {instrument: k04, inputs: {x: 3}}` | `y = 12`. |
| A8 | design | `tools/call run_k04 {x: 3}`, a name the client never listed | `y = 12`. Invntr finds tools by name when called. The protocol does not promise this. |
| | | **hook `revoke`** | |
| A9 | protocol | `tools/call run_k02 {x: 3}` (from the kept list) | Refused; the `runs` counter does not move. |
| A10 | design | the same call | The refusal is an `isError` result whose text names the next tool, one the client holds. |
| A11 | design | `tools/call invntr_run {instrument: k02, inputs: {x: 3}}` | Refused; counter unchanged; names the next tool. |

## Part C: wrong and unknown calls (same client, same session, after Part A)

| Step | Kind | The client sends | Expected |
|---|---|---|---|
| C1 | protocol | `tools/call run_k99 {x: 1}` (no such tool) | Refused (a JSON-RPC error or an `isError` result); counter unchanged. |
| C2 | design | the same call | An `isError` result that names the next tool. (The MCP specification lists an unknown tool among the protocol errors, answered with a JSON-RPC error. Invntr answers with an `isError` result instead, so a model sees it: a design choice, and C1 passes either way.) |
| C3 | protocol | `tools/call run_k01 {t: 2}` (`t` is `run_k03`'s input) | Refused; the error names `t`; counter unchanged. |
| C4 | design | `tools/call invntr_run {instrument: k01, inputs: {t: 2}}` | The same. |
| C5 | protocol | `tools/call run_k01 {inputs: {x: 2}}` (the stable tool's shape sent to a listed tool) | Refused, not run on the default `x`; counter unchanged. |
| C6 | design | `tools/call invntr_run {instrument: k01, x: 2}` (`x` beside `instrument`) | Refused, not run on the default `x`; counter unchanged. |
| C7 | design | `tools/call invntr_run {instrument: k99, inputs: {x: 1}}` | Refused; names the next tool; counter unchanged. |

## Part B: a client that lists again when told

Start the server fresh (`reset`), with a new session.

| Step | Kind | The client sends | Expected |
|---|---|---|---|
| B1 | protocol | `initialize`, `notifications/initialized`, `tools/list` | As A2. |
| | | **hook `admit`** | |
| B2 | protocol | `ping` | `notifications/tools/list_changed` arrives (before the reply, or within a short wait). |
| B3 | protocol | `tools/list` | The new list is the old one plus `run_k04`. Nothing else is added or removed. |
| B4 | protocol | `tools/call run_k04 {x: 3}` | `y = 12`. |
| | | **hook `revoke`** | |
| B5 | protocol | `ping`, then `tools/list` | The list either keeps `run_k02` (Invntr does: a call explains the refusal) or drops it. Nothing else changes. If it drops it, a `list_changed` must have come. |
| B6 | protocol | `tools/call run_k02 {x: 3}` | Refused; counter unchanged. |

## Which steps are which

- **Protocol (14 steps): A1, A2, A4, A5, A9, B1 to B6, C1, C3, C5.** They rest on three sentences
  of the [MCP specification 2025-06-18, Tools](https://modelcontextprotocol.io/specification/2025-06-18/server/tools):
  "When the list of available tools changes, servers that declared the `listChanged` capability
  **SHOULD** send a notification"; under Security, "Servers **MUST**: Validate all tool inputs";
  and under Error Handling, "Unknown tools" and "Invalid arguments" are listed as protocol errors.
  Whether a refused call ran anyway is not in the specification, but no server should run it.
  C3 and C5 are protocol steps for a tool whose input schema forbids other inputs, as the mock's
  do (`additionalProperties: false`). If your schema allows extra inputs, the specification does
  not make you refuse them; a fail there still means a tool ran on its defaults when it was handed
  inputs it does not have.
- **Invntr's design (10 steps): A3, A6, A7, A8, A10, A11, C2, C4, C6, C7.** These test the stable
  tools (`invntr_instruments`, `invntr_run`), finding a tool by name when called, and refusals that
  name the next tool in their text. They are why a client that never refreshes still reaches a new
  tool. Another design (a client that must refresh, a gateway, a search tool) can skip them with
  `--protocol-only`.

Invntr also has a mode with more than `--max-inline-tools` instruments, where `tools/list` has no
`run_<name>` tools at all and `invntr_run` is the only way in. This plan does not cover it;
`tests/e2e.py` sections 12 to 15 do (20 instruments, then a 21st).

## Running it

```sh
python3 interop/check.py -- python3 interop/mock_server.py          # the mock: hooks built in
python3 interop/check.py --hooks "YOUR HOOKS COMMAND" -- YOUR SERVER COMMAND
python3 interop/check.py --protocol-only --hooks "..." -- ...       # skip the design steps
```

`check.py` starts the server once per part, with the environment variable `INTEROP_STATE` set to a
new empty folder, and runs `HOOKS reset`, `HOOKS admit`, `HOOKS revoke` and `HOOKS runs` with the
same variable set. Your hooks command does whatever your server needs: write a config, call an
admin API, drop a file. Without `--hooks`, the hooks command is the server command itself (the mock
answers `python3 mock_server.py admit` and so on).

For the real Invntr kernel, [`invntr_hooks.py`](invntr_hooks.py) is the hooks command. The kernel
needs a step the mock does not: its instruments must pass their known answers before they run. So
`reset` writes `k01` to `k03` and admits them (`invntr admit --all`), and `admit` writes `k04` and
admits it (`invntr admit k04`). Its run counter is the number of objects in the lab's store: every
real run writes a file holding the time in nanoseconds, a refusal writes none.

```sh
python3 interop/check.py --hooks "python3 interop/invntr_hooks.py /path/to/invntr" \
    -- python3 interop/invntr_hooks.py /path/to/invntr serve
```

`--transcript FILE` writes every message both ways, every hook (with what it printed) and every
verdict as JSON lines.
