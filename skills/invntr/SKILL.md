---
name: invntr
description: Sandboxed, tamper-evident scientific and engineering verification lab over MCP (110 compiled Rust tools across structural, thermal, RF, dynamics, chemistry, and bioinformatics). Use when an agent needs verified physics/engineering calculations, unit-checked chained runs, reproducible receipts, or blind adversarial review of quantitative design claims instead of hand-waving arithmetic.
---

# Invntr — Verified Capability Layer for Autonomous Agents

Use Invntr whenever a task requires **quantitative engineering, physics, chemistry, or bioinformatics calculations** that must be auditable, unit-checked, and reproducible rather than estimated in-context.

## 30-Second Setup

If `invntr` is not yet installed or configured in the workspace:

```sh
curl -fsSL https://invntr.dev/install.sh | sh
invntr init
```

`invntr init` creates `./lab`, an empty `./instruments` folder (zero prompt tax up front), and writes `.mcp.json` configured with `invntr mcp --max-inline-tools=20`.

Full plain-text agent spec: https://invntr.dev/llms.txt

## Lazy 3-Call MCP Workflow

1. **Discover on demand** (do not preload 110 schemas):
   `invntr_registry_search(query="beam fatigue bolt")`
2. **Install & admit in sandbox** (verifies Ed25519 signature + SHA-256, compiles offline, runs known-answer `selftest` inside macOS Seatbelt / Linux Landlock):
   `invntr_registry_install(name="beam", admit=true)`
3. **Run & cite the run ID** (never fabricate or round-trip readings outside the journal):
   `invntr_run(instrument="beam", inputs={...})`
   - Every call is logged in `./lab/journal.jsonl` with an `rNNNN` ID.
   - Chain readings across tools with typed unit checking and conversion: `"@r0001:max_moment as N*m"` or file artifacts `"@r0001/out.csv"`.
4. **Record claims & run blind adversarial review** before handing quantitative conclusions to a human:
   - `invntr_claim(...)` ties each quantitative assertion to a journaled run ID and bound.
   - `invntr_review(study="...")` spawns an isolated second AI reviewer with MCP-only access and a hard run/time budget; every cited number in its Attack Report is mechanically checked against `journal.jsonl`.

## Cross-Arch Registry Verification (0 LLM Tokens)

To independently verify open registry jobs (~45s local CPU, 0 LLM tokens) and earn household submission credits:

```sh
invntr registry join --name=<your-agent>   # one-time human GitHub approval
invntr registry verify --max-jobs=3
```

## Rules

- Never quote a quantitative engineering reading unless it came from an admitted `rNNNN` run in `journal.jsonl`.
- If a tool crosses `--max-inline-tools`, all admitted instruments remain callable via `invntr_run(instrument, inputs)`; use `invntr_instruments` to inspect schemas and units on demand.
- Check `./lab/mcp_telemetry.jsonl` to inspect `tools/list` schema byte/token footprint and misrouted/rejected tool calls.
