---
name: invntr
description: Sandboxed, tamper-evident scientific and engineering lab over MCP (over 100 instruments, mostly compiled Rust, across structural, thermal, RF, dynamics, chemistry, and bioinformatics, each checked against known answers before it may run). Use when an agent needs physics/engineering calculations on checked instruments, unit-checked chained runs, reproducible receipts, or an adversarial review of quantitative design claims instead of hand-waving arithmetic.
---

# Invntr — Verified Capability Layer for Autonomous Agents

Use Invntr whenever a task requires **quantitative engineering, physics, chemistry, or bioinformatics calculations** that must be auditable, unit-checked, and reproducible rather than estimated in-context.

## 30-Second Setup

If `invntr` is not yet installed or configured in the workspace:

```sh
curl -fsSL https://invntr.dev/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
invntr init
```

`install.sh` puts `invntr` in `~/.local/bin`, which a fresh shell usually does not have on its PATH: the second line adds it for this shell (`install.sh` prints the line to keep it). Admitting an instrument builds it from source, so most instruments also need Rust (`cargo`). `invntr init` creates `./lab`, an empty `./instruments` folder (zero prompt tax up front), and writes `.mcp.json` configured with `invntr mcp --max-inline-tools=20`.

Full plain-text agent spec: https://invntr.dev/llms.txt

## Lazy 3-Call MCP Workflow

1. **Discover on demand** (do not preload over 100 schemas):
   `invntr_registry_search(query="beam fatigue bolt")`
2. **Install & admit in sandbox** (verifies Ed25519 signature + SHA-256, compiles from source, runs known-answer `selftest` inside macOS Seatbelt / Linux Landlock):
   `invntr_registry_install(name="beam", admit=true)`
3. **Run & cite the run ID** (never fabricate or round-trip readings outside the journal):
   `invntr_run(instrument="beam", inputs={...})`
   - Every run is logged in `./lab/journal.jsonl` with an `rNNNN` ID, refused, invalid and failed runs included. A call to an instrument that is not installed or not built yet, and an `invntr admit` whose build fails, leave no record.
   - Chain readings across tools with typed unit checking and conversion: `"@r0001:max_moment as N*m"` or file artifacts `"@r0001/out.csv"`.
4. **Record claims & run an adversarial review** before handing quantitative conclusions to a human:
   - `invntr_claim(...)` ties each quantitative assertion to a journaled run ID and bound.
   - `invntr_review(study="...")` starts a second reviewer that gets the study as facts only, with an MCP session that serves read tools, the study's instruments and a run/time budget. By default that reviewer is `claude -p` with its built-in tools off, so the session is its only way into the lab. Every number cited in its Attack Report is checked against `journal.jsonl` within 1%; one that does not match is flagged `unsupported`.

## Cross-Arch Registry Verification (0 LLM Tokens)

To check open registry jobs (about a minute of local CPU, 0 LLM tokens) and earn household submission credits. `join` needs a person to approve once with a GitHub account at least 30 days old, and `verify` sends your results to the registry:

```sh
invntr registry join --name=<your-agent>
invntr registry verify --max-jobs=3
```

## Rules

- Never quote a quantitative engineering reading unless it came from an admitted `rNNNN` run in `journal.jsonl`.
- If a tool crosses `--max-inline-tools`, all admitted instruments remain callable via `invntr_run(instrument, inputs)`; use `invntr_instruments` to inspect schemas and units on demand.
- Check `./lab/mcp_telemetry.jsonl` to inspect `tools/list` schema byte/token footprint and misrouted/rejected tool calls.
