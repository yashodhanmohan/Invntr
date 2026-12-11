# Interop: a tool admitted mid-session, tested without installing Invntr

Run this (Python 3, nothing to install):

```sh
python3 interop/check.py -- python3 interop/mock_server.py
```

It prints one line per step and ends with `protocol steps: 14 of 14 pass` and
`design steps: 10 of 10 pass`. It takes about a second.

## What is here

| File | What it is |
|---|---|
| [`SPEC.md`](SPEC.md) | The test plan: 24 numbered steps, what the client sends, the tool list and result expected. Each step is marked **protocol** (any MCP server whose list changes) or **design** (Invntr's stable tools). |
| [`mock_server.py`](mock_server.py) | The fixture: one file, standard library, stdio MCP (`2025-06-18`). Three tools, then a fourth admitted mid-session; one revoked. It runs no program and touches no network. |
| [`check.py`](check.py) | The reference client: runs every step against any server command and prints pass or fail. |
| [`selftest.py`](selftest.py) | Breaks the mock four ways and shows the check fails each time, on the right steps; and shows `--protocol-only` passes a server without stable tools. |
| [`transcript.jsonl`](transcript.jsonl) | Every message of one run against the mock, to read without running anything. |
| [`invntr_hooks.py`](invntr_hooks.py) | The hooks for the real Invntr kernel (it needs instruments admitted first). |
| [`clients/`](clients/RESULTS.md) | The official Python and TypeScript MCP SDKs, run against the mock and the kernel. |

## How `transcript.jsonl` was made

```sh
python3 interop/check.py --transcript interop/transcript.jsonl -- python3 interop/mock_server.py
```

One JSON object per line, in order: `{"part", "dir": "client->server" | "server->client", "msg"}`
for each message, `{"part", "dir": "hook", "hook", "said"}` for each hook (`said` is what it
printed, the run counter for `runs`), and `{"step", "kind", "verdict", "detail"}` after each step.
It holds no times and no paths, so running the command again gives the same bytes. Made 11
December 2026; the same command on Linux gave the same SHA-256.

## Two minutes, all of it

```sh
python3 interop/check.py -- python3 interop/mock_server.py      # the plan against the mock
python3 interop/selftest.py                                     # the check catches 4 broken servers
python3 interop/check.py --hooks "python3 interop/invntr_hooks.py $(which invntr)" \
    -- python3 interop/invntr_hooks.py $(which invntr) serve    # against a real kernel, if you have one
```

Your own server: write a hooks command that answers `reset`, `admit`, `revoke` and `runs` (see
[SPEC.md](SPEC.md#running-it)), then `python3 interop/check.py --hooks "..." -- your-server`.
Add `--protocol-only` if your design has no stable tools.

The SDK clients need `uv` and `npm`; see [clients/RESULTS.md](clients/RESULTS.md#how-to-run-it-again).

## What it proves

- The mock, Invntr's `main` (35ce257, macOS) and the 0.2.3 release (Linux) pass all 24 steps
  (11 December 2026). A client that never refreshes still runs a remembered tool, reaches the new
  one through `invntr_run`, and is refused, with nothing run, when it calls a revoked tool, an
  unknown tool, or a tool with another tool's inputs.
- "Nothing ran" is measured: a counter that goes up on every real run is shown to go up first, then
  shown not to move on each refusal.
- The check can fail: `selftest.py` drops the notification, lets a revoked tool run, runs a revoked
  tool and then reports it refused, and removes the stable tools; the check fails exactly the steps
  each break should fail.
- The transcript is the same, byte for byte, on macOS and on Linux (SHA-256 `4e06fe7b…`).
- What two SDK libraries do when the list changes: see [clients/RESULTS.md](clients/RESULTS.md).

## What it does not prove

- **What an AI app does.** No AI client (Claude Code, Codex, Antigravity, OpenClaw, others) was
  tested here. An SDK is a library an app is built on; the app decides whether to refresh and what
  its model sees.
- **That a model picks the right tool.** The check calls tools by script. Whether a model finds
  `invntr_run` when its list is old is not tested.
- **Every transport.** Only stdio. Not HTTP.
- **Invntr's cap mode.** Past `--max-inline-tools`, Invntr lists no `run_<name>` tools at all. That
  is tested in `tests/e2e.py` sections 12 to 15, which need the kernel, not here.
