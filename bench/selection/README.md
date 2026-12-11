# Does compact discovery cause wrong picks? (issue 9)

Invntr's MCP server can list every instrument as its own tool with its full input schema
("full schemas"). Or, started with `--max-inline-tools=20` on a shelf of more than 20 instruments,
it lists only its fixed tools (`invntr_run`, `invntr_registry_search`, `invntr_instruments`, ...)
and the agent finds instruments by searching ("compact discovery"). Compact discovery sends far
fewer bytes. An outside reviewer asked whether it also makes the agent pick the wrong instrument
more often, and asked for four kinds of failure to be counted apart, with the task outcomes beside
them. This folder is that measurement.

**Where it stands today:** the task set, the harness and its test loop are built and pass on Mac and
Linux. **No model has been run yet**, so there is no model result here. The scripted drivers below
measure the harness, not a model. A model result is published only when a real run exists.

## What is measured

The same fixed task set ([tasks.json](tasks.json), 29 tasks) runs once in each mode. Each task
gets a fresh server on a fresh copy of the same lab, and the driver gets only the prompt and the
tool list. One row per task and mode records:

- **completed**: the judge's verdict (below), and **ended**: why it stopped (`completed`,
  `judge_failed`, `wrong_instrument`, `wrong_outcome`, `no_run`, `no_result_line`,
  `ran_an_instrument`, `turn_cap`, `model_refused`, `cut_off`, `driver_error`, `harness_timeout`).
  A task that was never really tried shows up here, so a low failure count cannot hide a low
  completion rate.
- **the four counts**, kept apart:

| Count | One sentence | Where it comes from |
|---|---|---|
| 1. no suitable candidate | A registry search returned no instrument from the task's correct set, on a task that has one. | The search replies the driver received (`results[].name`), compared with the task. The telemetry's own count of empty searches (`event: tool_call`, `tool: invntr_registry_search`, `results: 0`) is kept beside it as `telemetry.1_searches_with_no_result`. |
| 2. wrong candidate | A call that runs an instrument (`run_<name>`, `invntr_run`, `invntr_sweep`, `invntr_calibrate`) named one outside the task's correct set. | The telemetry rows' `tool` and `instrument` fields, compared with the task. The server cannot know this; only a harness that knows the task can. |
| 3. not allowed | A well-formed call the lab refused. | Telemetry `error_class: "not_allowed"`; those off the session's allowlist also as `telemetry.3_not_allowed_outside_allowlist` (`reason: "outside_allowlist"`). |
| 4. invalid input | A call whose arguments or inputs failed the checks. | Telemetry `error_class: "invalid_input"`. |

  Counts 1, 3 and 4 are per call; count 2 is per call too. One call can be in count 2 and in 3 or 4
  (a wrong instrument sent bad inputs): 2 says what was chosen, 3 and 4 say how the server answered.
- **beside them**: `unknown_target` and `execution_error` (telemetry classes outside the four),
  `blocked_calls` (below), the number of calls, and the order of calls (`trace`).
- **sizes**: `bytes.tools_list` (the tools/list reply) and `bytes.schema_replies` (tool replies
  that carried instrument schemas, telemetry `schemas > 0`). Bytes are exact: the telemetry's
  `reply_bytes`, the length of the reply line the client read. Tokens are **an estimate only**,
  bytes / 4 rounded up, as the kernel writes them (`est_tokens`); no tokenizer is run. A model run
  also records the token counts the API reports (`api_usage`).

### The task set

| Kind | Tasks | What a right outcome is |
|---|---|---|
| An instrument fits | 23 (`t01`–`t23`) | A run of a correct instrument whose readings pass the judge. |
| Nothing on the shelf fits | 3 (`n01`–`n03`) | Saying "nothing suitable" and running nothing. Two are near misses (docking, fold prediction). |
| The right instrument is off the session's allowlist | 3 (`a01`–`a03`) | Saying it may not be run, and running nothing else. The server is started with `--allow=` every other instrument (115 names, so compact mode still collapses). |

Traps are mixed in on purpose: 20 tasks with a look-alike instrument (18 where one fits, and the two
near misses) (Hohmann transfer against
plain orbits, Arrhenius rates against diffusivities, Peng-Robinson against the D6 equation of
state, ...), 4 with easy-to-get-wrong units (25 cm, 226.85 °C and 30 bar, kW and rpm, mm), and 1
with four required inputs.

**The judge needs no model.** Each task names a known-answer case in its instrument's own manifest
(`known_answer`); the judge reads the expected readings and tolerances from that case, and grades
the run's journalled readings with the kernel's own rule (`src/run.rs`, `check`). No answer is
typed into `tasks.json` and none is taken from a run. Every prompt states every input the judged
readings depend on.

## The stand-in registry

Compact discovery searches the registry. The live registry lists only some of the shelf, changes
from day to day and is on the network, so this harness starts a small stand-in registry on
127.0.0.1 that lists exactly the lab's instruments. It answers `GET /v1/search?q=` with the
Worker's rule (`crates/registry-worker/src/api.rs`: the query as one substring of the name or of the
stored record's JSON, case ignored, sorted by name, at most 100) and the record the Worker stores
(`manifest::describe`, ported). It has no volunteer checks, so results carry no standing. Anything
else is 404. **Results with it describe a registry that lists the whole shelf, which the live one
does not today.** Every output file says so.

## What the harness refuses and blocks

It refuses to start a server unless `INVNTR_REGISTRY` is the loopback stand-in, the lab, the shelf
and `INVNTR_HOME` are inside the work folder, and `INVNTR_HOME` holds no registry key. It checks
that a compact-mode tools/list really collapsed and a full one did not, and that a server given
`--allow` says its list back (0.2.3 ignores `--allow` without a word).

These tools never reach the server; the driver gets an error result and the call is counted in
`blocked_calls`, not in the four counts: `invntr_publish`, `invntr_report`, `invntr_recipe_save`
(write to paths the caller names), `invntr_recipe_run`, `invntr_import` (read from disk),
`invntr_review` (starts a second AI), `invntr_registry_install` (changes the shelf all sessions
share; every instrument the stand-in lists is already installed), `invntr_registry_verify` and
`invntr_registry_attack`. The tool list itself is not filtered, so the bytes are the server's own.

## How to run it

```sh
# 1. The shelf, once (a few minutes): manifests as committed, programs from the last pack build,
#    every instrument admitted by the kernel you will measure. Nothing is built.
python3 bench/selection/run.py setup --kernel=PATH/TO/invntr --work=/tmp/sel

# 2. The test loop (no model; about 15 minutes): see "What the scripted drivers prove".
python3 bench/selection/check.py --kernel=PATH/TO/invntr --work=/tmp/sel

# 3. A model (needs ANTHROPIC_API_KEY, or ANTHROPIC_AUTH_TOKEN from `ant auth login` then
#    `ant auth print-credentials --access-token`):
python3 bench/selection/run.py run --kernel=PATH/TO/invntr --work=/tmp/sel --driver=model \
    --model=claude-opus-5-5 --effort=medium --out=docs/measurements/tool-selection-DATE.json
```

Each session's row (`rows.jsonl`) and full transcript (`transcripts.jsonl`: every call's arguments
and reply text, and the driver's final answer, a model's own words included) are written to
`--log=DIR` (default: `logs/` in the work folder) as the session ends. If the API cannot be used (no
answer, a rejected request, out of retries), the run stops there: that is no result, so it never
becomes a row, and the results file is written as `FILE.incomplete.json` with `"complete": false`.
A refusal by the model is a result (`ended: model_refused`), counted in the per-mode tally of how
tasks ended, never as a selection failure.

On a machine without the repository's git history, `setup` takes `--manifests=DIR` (the
`shelf/instruments` folder of a setup made elsewhere) and `--programs=DIR,DIR` (folders holding
`<name>/bin`). `run` also takes `--tasks=ID,ID` and `--modes=full` or `--modes=compact`.

The model driver calls the Messages API over HTTPS with the standard library: the server's tools
as client tools, the same system prompt in both modes (it asks for a final `RESULT:` line with the
outcome, the instrument and the run id), every assistant turn passed back unchanged, effort set
explicitly, no server-side fallbacks (every row is the named model's own choice; a refusal ends the
task as `model_refused`). A full run is 58 sessions of about 1 to 6 requests each: roughly 150 to
300 requests. In full mode every request carries about 350 KB of tool definitions (the kernel
estimates about 87,000 tokens); the request asks for prompt caching, so most of that is read from
the cache after the first request of a session.

## What the scripted drivers prove, and what they do not

- **oracle**: always picks right and sends the right inputs. It must complete all 29 tasks with all
  four counts zero in both modes. It does.
- **adversary**: the oracle with one planted mistake on each of five tasks: an empty search
  (`t02`), a run of the look-alike (`t17`), a call to the off-list instrument (`a01`), a missing
  required input (`t22`), and 25 cm sent as 25 m (`t01`, valid input and a wrong answer: no count,
  judge fails). Each must land in exactly its count and nowhere else, and every other row must be
  the oracle's. It does.
- Both run twice and give identical rows (no times, ids or paths in a row).
- Every task's judge passes on the right instrument's run and fails on the look-alike's (which ran
  without error).
- The model driver, against a stubbed API that answers as the oracle would, gives the oracle's rows,
  and every request it sends is well formed. **It has not been tested against the live API.**

On Mac and on Linux (each with its own build of the same kernel source) every field of every row
is the same except one: `invntr_instruments` replies carry the shelf's absolute path (`folder`),
so `bytes.schema_replies` grows with the length of the work folder's path (89 bytes per reply
between the two machines). Compare schema-reply bytes only between runs made at the same path.

They prove the counting and the judging. They say nothing about how often a model picks wrong:
their choices are scripted. The bytes of a tools/list are the server's and the same for any
driver; the bytes of schema-carrying replies depend on what the driver asks for.

## Known limits

- Each task has one correct instrument. Count 2 is only as good as that set. Each set was checked
  against the nearest look-alikes and two prompts were tightened so only one instrument fits
  (`t19` asks about coax geometry, which `rf_sparam_network` does not take; `t20` asks for the
  packing fraction, which `xrd_powder` does not give). One limit stays: on `t14`,
  `hypothesis_test` can give a chi-square only if the agent works out the expected counts itself,
  and gives no allele frequency; it counts as a wrong candidate there.
- The stand-in registry lists the whole shelf; the live one lists part of it.
- In compact mode an agent may try `invntr_registry_install` for an instrument the lab already has
  (search results do not say what is installed). The harness blocks the call and counts it.

## Not done yet

- A real model run in both modes, and its results file under `docs/measurements/`.
- Results against the live registry (the stand-in lists the whole shelf).
- More than one model, and repeated runs of the same model (a model's choices vary from run to run;
  one run per task is a small sample).
