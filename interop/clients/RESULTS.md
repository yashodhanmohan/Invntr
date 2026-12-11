# What the official MCP SDKs do with `notifications/tools/list_changed`

**This shows what two SDK libraries do. An SDK is not an AI client.** What Claude Code, Codex,
Antigravity, OpenClaw or any other app does with these libraries (or its own code) is still
**not tested**. An app can register a handler and refresh; these rows say only what happens when
it does not, and what the library offers when it does.

Each client ([`python/observe.py`](python/observe.py), [`typescript/observe.mjs`](typescript/observe.mjs))
connects over stdio, lists the tools once, has `k04` admitted from outside the session, then makes
calls without asking for the list again. The server counts every `tools/list` request it answers,
so a refresh the SDK made on its own shows up even though the application never asked for one.
Every number below is in [`observations.jsonl`](observations.jsonl), one row per run.

## The table

Date: 11 December 2026. "Server lists" is the server's count of `tools/list` requests: 1 after
the application's first list, then the count after each stage.

| Client | Version | Machine | Server | Notification reaches the application? | SDK lists again by itself on `list_changed`? | Call to the never-listed `run_k04` | Remembered `run_k02`, `run_k01` | Server lists: after notification / after `run_k04` call |
|---|---|---|---|---|---|---|---|---|
| Python SDK, `mcp.Client`, no `message_handler` | `mcp` 2.3.0, Python 3.13.6 | macOS 26.7.2, Apple M3 Pro | mock; Invntr `main` 35ce257 | Nothing registered, nothing seen | **No** | Works, `y = 12`. The SDK first sends its own `tools/list` (to read the tool's output schema) | Work (`y = 6`, `y = 3`) | 2 / 3 (the 2 is the application's second list before the change) |
| Python SDK, `mcp.Client` with `message_handler` | same | same | mock; Invntr 35ce257 | **Yes**: the handler gets a `ToolListChangedNotification` | **No** | Works, `y = 12`, same extra `tools/list` | Work | 2 / 3 |
| Python SDK, both ways | `mcp` 2.3.0, Python 3.13.18 | Ubuntu, Linux 7.0.0-43, x86_64 | mock; Invntr 0.2.3 release | Same as the two rows above | **No** | Works, same extra `tools/list` | Work | 2 / 3 |
| TypeScript SDK, `Client` with no options | `@modelcontextprotocol/sdk` 1.30.0, Node 24.7.0 | macOS 26.7.2, Apple M3 Pro | mock; Invntr 35ce257 | **No**: with no handler, the SDK drops it without a word | **No** | Works, `y = 12`, no extra `tools/list` | Work | 1 / 1 |
| TypeScript SDK, application registers a handler (`setNotificationHandler`) | same | same | mock; Invntr 35ce257 | **Yes** | **No** | Works, no extra `tools/list` | Work | 1 / 1 |
| TypeScript SDK, `new Client(..., {listChanged: {tools: {onChanged}}})` | same | same | mock; Invntr 35ce257 | **Yes**: `onChanged` gets the new list, `run_k04` in it | **Yes**, after its 300 ms debounce (option defaults: `autoRefresh: true`, `debounceMs: 300`) | Works, no extra `tools/list` | Work | 2 / 2 |
| TypeScript SDK on Linux | | | | **Not tested** | | | | |
| TypeScript SDK 1.32.2 (newest on npm) | | | | **Not tested**: this machine's npm setting `before=2026-07-28` allows 1.30.0 at most, and it was kept | | | | |
| Python SDK 1.x | | | | **Not tested** | | | | |
| Python SDK 2.3.0 on a `2026-07-28` connection (`Client.listen(tools_list_changed=True)`, its main route for list changes on that version) | | | | **Not tested**: neither server speaks `2026-07-28`, so the SDK fell back to `initialize` | | | | |

What the rows have in common, on both servers and both machines: a tool the client remembers still
works after the admission, and a tool the client never listed works when called by name (Invntr
and the mock find tools by name when called; another server may refuse that).

## How it was observed

- **Servers.** `interop/mock_server.py`, and the Invntr kernel through `interop/invntr_hooks.py`:
  on the Mac a clean build of `main` at 35ce257, on Linux the 0.2.3 release build.
- **Counting `tools/list`.** The mock adds one to a counter file for each `tools/list` it answers;
  the kernel writes one `tools_list` row to its lab's `mcp_telemetry.jsonl`. The `lists` hook reads
  either. It is read after each stage, so a list sent when `run_k04` is called is not mistaken for
  a refresh on the notification.
- **Waiting.** After the admission, the first request is the call to `run_k02`. Both servers send
  the notification just before that reply. Each client then waits 1 second (longer than the
  TypeScript debounce) before it reads anything.
- **The agreed protocol version.** Python SDK 2.3.0 first sends `server/discover` (the 2026-07-28
  way to start). Both servers answer "method not found", and the SDK falls back to `initialize`,
  asking for `2025-11-25`. The mock answers `2025-06-18` (the one version it speaks), which the SDK
  accepts. The kernel answers `2025-11-25`, because it repeats whatever version the client asks
  for. The TypeScript SDK sends no `server/discover`; its first message is `initialize`
  asking for `2025-11-25` (its `LATEST_PROTOCOL_VERSION`), and it got the same two answers. Both
  handshakes were read on the wire with `tee` between the SDK and the mock.
- **From the SDK source (read, not only run).** Python 2.3.0: `ClientSession.validate_tool_result`
  calls `list_tools()` when a successful result comes from a tool it has not listed; that is the
  extra request in the table. Its `Client` also clears a response cache on `list_changed`; on these
  connections (protocol 2025) a second `list_tools()` still reached the server. TypeScript 1.30.0:
  `Protocol._onnotification` drops a notification with no handler;
  `Client._setupListChangedHandler` is the opt-in refresh.

## How to run it again

```sh
cd interop/clients/python
uv venv .venv && uv pip install --python .venv/bin/python -r requirements.txt
.venv/bin/python observe.py                                   # against the mock
.venv/bin/python observe.py --hooks "python3 ../../invntr_hooks.py /path/to/invntr" \
    -- python3 ../../invntr_hooks.py /path/to/invntr serve      # against a kernel

cd ../typescript
npm ci
node observe.mjs                                              # against the mock
node observe.mjs --hooks "python3 ../../invntr_hooks.py /path/to/invntr" \
    -- python3 ../../invntr_hooks.py /path/to/invntr serve
```

`requirements.txt` pins `mcp==2.3.0`; `requirements-lock.txt` is every package that was installed.
`package.json` and `package-lock.json` pin `@modelcontextprotocol/sdk` 1.30.0 and its dependencies.
