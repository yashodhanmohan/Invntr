# A session's allowlist: which instruments may run

Allowlists ship in 0.2.4. Earlier 0.2.3 binaries ignore `--allow` without an error and let every admitted instrument run. Confirm that the server echoes its allowlist in `initialize` before you depend on it.

## What it is for

An agent can inspect the full shelf, while a task runs only the instruments it needs. Reading schemas and executing code are separate permissions. Without an allowlist, any admitted instrument is one wrong call away. With one, the kernel blocks off-list tools before execution.

## How to set it

The person or launcher starting the MCP server sets the allowlist. An agent inside the session cannot change it or add instruments.

```sh
invntr mcp --allow=beam,pendulum
invntr mcp --allow-file=task-instruments.txt
```

- `--allow=a,b` accepts comma-separated instrument names.
- `--allow-file=PATH` reads names separated by newlines, commas, or spaces (`#` starts a comment).
- You can pass both flags; the session allows the union of both sets.
- **It fails closed.** An empty list, invalid name, or unreadable file stops the server immediately. A bad list never grants full access.
- An allowed instrument does not need to be installed yet; the session can install it later.
- With `--review=SESSION` active, the blind reviewer can use only instruments present on both lists.

The server confirms its allowlist in two responses:

- `initialize`: adds one sentence at the end of `instructions` and sets `_meta["invntr.dev/allowlist"]`.
- `tools/list`: sets `_meta["invntr.dev/allowlist"]` and adds the same sentence to `invntr_run`.

## What it governs

The allowlist governs **every call that runs an instrument or edits `instruments/`**. Off-list calls are refused:

| Call | Why it is governed |
|---|---|
| `run_<name>`, `invntr_run` | Executes the instrument program. |
| `invntr_sweep`, `invntr_calibrate` | Executes the program across parameter sets. |
| `invntr_replay` | Re-executes a past run. |
| `invntr_selftest` | Compiles source packages and executes all known-answer tests. |
| `invntr_recipe_run` | Checks all steps upfront; refuses the whole recipe if any step uses an off-list instrument. |
| `invntr_publish` with `replay` | Replays cited runs; refused before the first replay. Allowed without `replay`. |
| `invntr_review` | Runs instruments during checks; narrows `"all"` to the allowlist and blocks custom `--reviewer` commands. |
| `invntr_registry_install` | Writes packages into the shared `instruments/` shelf; refused for off-list names even with `admit: false`. |
| `invntr_registry_verify` | Runs pending jobs in a throwaway sandbox; requires an allowlisted `name` and checks the returned job. |
| `invntr_registry_install` or `invntr_registry_verify` with `"registry"` | Refused whenever an allowlist is set so custom registries cannot inject untrusted code under an allowed name. |
| `invntr_report`, `invntr_recipe_save`, `invntr_publish` targeting `instruments/` | Refused when the output path falls inside `instruments/` so sessions cannot alter the shared shelf. |

Read-only tools run outside the allowlist: `invntr_instruments`, `invntr_registry_search`, `invntr_journal`, `invntr_show`, `invntr_file`, `invntr_stale`, `invntr_study`, `invntr_import`, `invntr_claim`, `invntr_claims`, `invntr_view`, and `invntr_registry_attack`. Reports, saved recipes, and static pages writing outside `instruments/` remain allowed.

**Admitting.** A selftest builds and runs code, so the allowlist governs `invntr_selftest`.

**Installing.** Installing writes into `instruments/`, which other sessions share. Read candidate instruments safely with `invntr_registry_search` instead.

## Where it is checked

1. **Before dispatch.** The MCP server checks the requested instrument name before opening or searching the folder. Even missing instruments fail as `not_allowed` instead of prompting an install.
2. **Below dispatch, in the lab.** `run::execute` and `run::admit` enforce the allowlist before writing to the journal. Sweeps, calibrations, recipes, replays, and reviews check it before running anything.

A refused call writes no journal entry, spends no run ID, and starts no subprocess. Section 18 of `tests/e2e.py` checks that refused calls leave the store and journal unchanged.

## What a refusal looks like

```json
"_meta": {
  "invntr.dev/error_class": "not_allowed",
  "invntr.dev/next_step": {"tool": "invntr_instruments", "arguments": {},
    "why": "this session may run only the instruments on its allowlist: invntr_instruments marks each one \"callable\" ..."}
}
```

The error names the instrument, states that nothing ran, and prints the session's allowlist. Telemetry logs `error_class: "not_allowed"` and `reason: "outside_allowlist"`, separate from `not_admitted`. `tools/telemetry_summary.py` reports it separately under `3_not_allowed_outside_allowlist`. See [mcp-telemetry.md](mcp-telemetry.md).

## What discovery shows

- `tools/list` exposes `run_<name>` only for allowed instruments alongside all meta-tools. `--max-inline-tools` counts only allowed instruments.
- `invntr_instruments` lists **every** installed instrument with `"callable": true` or `false` plus the `"allowlist"` array.
- `invntr_registry_search` marks each hit with `"callable": true` or `false`.
- `_meta["invntr.dev/catalogue_version"]` includes the allowlist, so sessions with different lists see distinct versions.

Without `--allow`, these allowlist fields stay omitted and replies keep their standard format.

## Limits, said plainly

- The allowlist checks names, not versions or hashes. If a listed instrument changes on disk, it must pass its selftest again. A session can still install a newer registry version of a listed instrument and run it after admission.
- An allowed instrument can execute another tool's binary via `hash_files`. For example, `--allow=drawing` runs `solid` binaries even though calling `solid` directly fails. The allowlist controls which instruments a session invokes, not which files a listed manifest runs.
- The server rejects unknown flags and typos such as `--allowlist=` or `--Allow=`. Released `0.2.3` kernels ignore `--allow` silently.
- **Not tested:** a full install from a second registry URL. Unit tests confirm the refusal occurs before network access.
- The allowlist constrains the Invntr MCP server, not other shell or file tools available to an agent.
- CLI commands (`invntr run`, `invntr admit`) have no allowlist because you invoke them directly.
