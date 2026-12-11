# A session's allowlist: which instruments may run

This is on `main`. The released 0.2.3 does not have it: 0.2.3 ignores `--allow` without a word and
lets every admitted instrument run (tested: started with `--allow=zzz`, it listed and ran an
instrument not on the list). Check that the server you start says its list back (below)
before you rely on it.

## What it is for

An agent should be able to see the whole shelf, but a task should be able to run only the
instruments it needs. Seeing and running are two different permissions. Without a list, any admitted
instrument is one wrong pick away. With a list, a wrong pick is refused before anything runs.

## How to set it

The person or program that starts the MCP server sets the list. The agent inside the session cannot
change it: no tool adds a name.

```sh
invntr mcp --allow=beam_static,pendulum
invntr mcp --allow-file=task-instruments.txt
```

- `--allow=a,b` takes names separated by commas.
- `--allow-file=PATH` reads a file: names separated by new lines, commas or spaces. `#` starts a
  comment.
- Give either, or both. With both, the session may run every name in either.
- **It fails closed.** An empty list, a name that is not an instrument name, or a file that cannot be
  read stops the server with an error. A bad list never means "everything".
- A name does not have to be installed yet. It can be installed later in the session.
- With `--review=SESSION` as well (a blind reviewer's server), the reviewer may use only instruments
  on both lists.

The server says its list back:

- `initialize`: one sentence at the end of `instructions`, and `_meta["invntr.dev/allowlist"]`.
- `tools/list`: `_meta["invntr.dev/allowlist"]`, and the same sentence in `invntr_run`'s description.

## What it governs

The list governs **everything that starts an instrument's program, and installing one into the lab.**
For a name off the list, each of these is refused:

| Call | Why it is governed |
|---|---|
| `run_<name>`, `invntr_run` | runs the program |
| `invntr_sweep`, `invntr_calibrate` | runs it many times |
| `invntr_replay` | runs it again |
| `invntr_selftest` | builds the program (a source package) and runs it on every known answer |
| `invntr_recipe_run` | runs every step; refused whole, before the first step, if any step names an instrument off the list, under `instrument` or under `sweep` (also with `admit: true`) |
| `invntr_publish` with `replay` | replays the study's runs; refused before the first replay. Without `replay` it runs nothing and is allowed |
| `invntr_review` | the reviewer runs instruments. Named instruments off the list are refused; `"all"` and the study's own are narrowed to the list. A `reviewer` command of your own is refused: it would run outside the lab and outside the list |
| `invntr_registry_install` | installs from the registry into the lab's shelf, and with `admit: true` builds and runs it. Refused for a name off the list, even with `admit: false`: installing changes the shared shelf, and the session could not use the instrument anyway |
| `invntr_registry_verify` | runs a pending registry version in a throwaway lab. With a list it needs `"name"`, on the list; the client also refuses a job the registry hands over for another instrument |
| `invntr_registry_install` or `invntr_registry_verify` with `"registry"` | refused with a list, whatever the name. Another registry signs with its own key, so it could serve other code under a listed name, and an install would put that code on the shelf every session shares. The session uses the lab's own registry |
| `invntr_report`, `invntr_recipe_save`, `invntr_publish` writing into the instruments folder | refused with a list. These tools write where the caller says, and a new folder on the shelf changes what every session sees. Any path outside the instruments folder is allowed |

These run nothing and are **not** governed: `invntr_instruments`, `invntr_registry_search`,
`invntr_journal`, `invntr_show`, `invntr_file`, `invntr_stale`, `invntr_study`, `invntr_import`,
`invntr_claim`, `invntr_claims`, `invntr_view`, `invntr_registry_attack` (it sends a report;
nothing runs here), and, when they write outside the instruments folder, `invntr_report`,
`invntr_recipe_save` and `invntr_publish` without `replay`.

**Admitting.** A selftest builds and runs the program, so it is governed like a run. An instrument off
the list cannot be admitted in this session.

**Installing.** Installing writes into the lab's instruments folder, which other sessions on the same
lab share. A session that may not run an instrument has no reason to change the shelf with it, so it
is refused too. To look at an instrument before choosing it, use `invntr_registry_search` (its short
form, or `full: true` for the whole record): that reads, and is allowed.

## Where it is checked

1. **Before dispatch.** The MCP server reads the instrument a call names (`run_<name>`, `instrument`,
   `name`, a replay's run) and refuses a name off the list before it looks the instrument up. So an
   off-list name is refused as off the list even when it is not installed, and its next step is
   never a call the list would refuse too.
2. **Below dispatch, in the lab.** `run::execute` and `run::admit` check the list before anything is
   journalled, and sweeps, calibrations, recipes, replays for a page and reviews check it before
   their first run. A call that reaches an instrument another way meets the list there.

A refused call journals nothing, makes no run id and starts no program. `tests/e2e.py` section 18
checks this the way sections 12 to 15 do: the lab's store, journal and run ids do not grow.

## What a refusal looks like

```json
"_meta": {
  "invntr.dev/error_class": "not_allowed",
  "invntr.dev/next_step": {"tool": "invntr_instruments", "arguments": {},
    "why": "this session may run only the instruments on its allowlist: invntr_instruments marks each one \"callable\" ..."}
}
```

The error text names the instrument, says nothing ran, lists what the session may run, and says the
list was set when the session started. In the telemetry the row has `error_class: "not_allowed"`,
`reason: "outside_allowlist"` and `category: "outside_allowlist"`, so it is counted apart from an
instrument that is only not admitted yet (`reason: "not_admitted"`). `tools/telemetry_summary.py`
prints it as its own line under "not allowed" (`3_not_allowed_outside_allowlist` in `--json`).
See [mcp-telemetry.md](mcp-telemetry.md).

## What discovery shows

- `tools/list` has `run_<name>` only for instruments on the list (a listed tool is one a client may
  call). The meta-tools are all there. `--max-inline-tools` counts the listed instruments.
- `invntr_instruments` shows **every** instrument, each with `"callable": true` or `false`, and the
  list itself as `"allowlist"`.
- `invntr_registry_search` gives each result `"callable": true` or `false`.
- The catalogue version (`_meta["invntr.dev/catalogue_version"]`) folds the list in, so two sessions
  with different lists on the same lab see different versions. Within one session the list does not
  change, so the version still changes only when the instruments do.

Without `--allow` none of these fields appear, and every reply is what it was before.

## Limits, said plainly

- The list is by name, not by version or by hash. An instrument on the list whose files change must
  still pass its selftest again before it runs, as always. So a session may install a newer version
  of a listed instrument from the lab's own registry and admit it; what it then runs is that
  version's code.
- An instrument can use another instrument's program. `drawing`, for one, runs the program in
  `solid`'s folder (its manifest lists that file in `hash_files`). `--allow=drawing` therefore runs
  code that lives in `solid`, though a call to `solid` itself is refused. The list limits which
  instruments can be called, not which files a listed instrument's own command starts.
- An option the server does not know stops it, and so does a near miss such as `--allowlist=` or
  `--Allow=`. The released 0.2.3 does neither: it ignores `--allow` and runs everything.
- Not tested: a whole install from a second registry was not run end to end. The call is refused
  before it reaches the network (a test shows the refusal and that nothing was stored).
- It limits what this server runs. It does not limit what the agent can do with its own tools
  outside Invntr (a shell, if the client gives it one).
- The command line (`invntr run`, `invntr admit`, ...) has no list: it is the person's own hand.
