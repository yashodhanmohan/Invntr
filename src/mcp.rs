//! MCP over stdio (newline-delimited JSON-RPC 2.0). Every instrument becomes a `run_<name>` tool.
//! The instrument folder is rescanned on every request, so an instrument dropped in while the
//! server runs appears at once, and the client is told with `notifications/tools/list_changed`.
//! Nothing but protocol is ever written to stdout: instrument output goes to files.

use crate::instrument::{self, scan};
use crate::lab::{base64, Lab};
use crate::run::{self, typical_duration, Plan};
use crate::review::{self, Session};
use crate::view;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// Serves MCP on stdio. With a review session (`invntr mcp --review=<session.json>`, started by
/// `invntr review` for its reviewer), only the tools a blind reviewer may use are listed and served,
/// and every run is checked against the review's budget first (`review::dispatch`).
/// When `max_inline_tools` is set and more than that many instruments are installed, `tools/list`
/// omits per-instrument `run_<name>` schemas in favor of `invntr_run` to keep context compact.
pub fn serve(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>) -> Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let mut signature = String::new();
    let mut initialized = false;
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                send(&mut out, &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}))?;
                continue;
            }
        };
        let sig = instrument_signature(lab);
        if initialized && sig != signature {
            send(&mut out, &json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}))?;
        }
        signature = sig;

        let method = msg["method"].as_str().unwrap_or("");
        let Some(id) = msg.get("id").cloned() else {
            if method == "notifications/initialized" {
                initialized = true;
            }
            continue;
        };
        let reply = match method {
            "initialize" => Ok(json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "invntr", "version": env!("CARGO_PKG_VERSION")},
                "instructions": if session.is_some() { review::INSTRUCTIONS } else { INSTRUCTIONS },
            })),
            "ping" => Ok(json!({})),
            "tools/list" => tools_with_telemetry(lab, session, max_inline_tools),
            "tools/call" => Ok(call(lab, &msg["params"], session)),
            _ => Err(anyhow::anyhow!("method not found: {method}")),
        };
        let resp = match reply {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{e:#}")}}),
        };
        send(&mut out, &resp)?;
    }
    Ok(())
}

const INSTRUCTIONS: &str = "Invntr is the lab for your user's scientific and engineering work. Reach for it whenever your user asks you to \
design, invent, size, simulate, calculate or check anything physical, chemical, biological or mathematical, and before you present such work as finished. \
A number you worked out yourself is a guess; a number from an Invntr run is a measurement with a receipt your user can replay. \
If no instrument fits, say so plainly, give your best estimate marked as unchecked, and offer to propose the missing instrument. \
Start with invntr_registry_search to find an instrument, \
invntr_registry_install (with admit: true) to install and verify it in your sandbox, and invntr_run (or run_<name>) \
to run it. An instrument runs only after its selftest has passed (invntr_selftest), and again after any change to its folder. Every run is journalled \
(invntr_journal, invntr_show) and can be replayed (invntr_replay). Chain runs by passing \"@<run id>/<file>\" for file \
inputs or \"@<run id>:<value>\" for any input. The kernel checks the unit of every number passed that way (declared in \
the manifests, or read from names like swing_mm): a mismatch is refused before the run, with what to write instead; \
\"@<run id>:<value> as <unit>\" converts (mm to m), \"... unchecked\" passes it as it is; the run's \"units\" says what was checked. Group the runs that answer one question with invntr_study. invntr_sweep runs one instrument over a grid or seeded random draws and gives statistics; \
invntr_calibrate fits chosen inputs of an instrument so its outputs match a measurement (every trial a journalled run, a budget the lab enforces, bands, held-out validation); \
invntr_stale lists runs made by an instrument that has changed since (or fed by such a run); invntr_report writes a study as a Markdown report; invntr_publish writes it as one self-contained HTML page where every number opens its receipt (the runs that fed it, unit checks, the selftests behind the instrument, replays). invntr_claim records what a design asserts, tied to one reading of one run, and invntr_review has a blind second AI attack those claims \
within a budget the lab enforces. New instruments are folders with an instrument.json dropped into the \
instruments folder; they appear without a restart. invntr_view writes a page a human can read.";

fn send(out: &mut impl Write, v: &Value) -> Result<()> {
    writeln!(out, "{}", serde_json::to_string(v)?)?;
    out.flush()?;
    Ok(())
}

fn instrument_signature(lab: &Lab) -> String {
    let (good, bad) = scan(&lab.instruments);
    let mut s: Vec<String> = good.iter().map(|i| format!("{}={}", i.name, i.hash().unwrap_or_default())).collect();
    s.extend(bad.iter().map(|b| format!("!{}", b.folder)));
    s.join(";")
}

fn tools(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>) -> Result<Vec<Value>> {
    let (good, _) = scan(&lab.instruments);
    let adm = lab.admissions()?;
    let journal = lab.journal()?;
    let mut tools = vec![];
    let inline = session.is_some() || max_inline_tools.is_none_or(|cap| good.len() <= cap);
    if inline {
        for i in &good {
            let admitted = adm.get(&i.name).and_then(|a| a["hash"].as_str()) == i.hash().ok().as_deref();
            let mut desc = format!("Instrument {} v{}. {}", i.name, i.version(), i.summary());
            if let Some(e) = i.manifest["estimate_s"].as_f64() {
                desc += &format!(" Manifest estimate: ~{e} s.");
            }
            if let Some((d, n)) = typical_duration(&journal, &i.name) {
                desc += &format!(" Typical: {d:.1} s over {n} runs.");
            }
            desc += if admitted { " Admitted." } else { " NOT admitted: call invntr_selftest first." };
            tools.push(json!({"name": format!("run_{}", i.name), "description": desc, "inputSchema": i.mcp_schema()}));
        }
    }
    let run_arg = json!({"type": "object", "properties": {"run": {"type": "string", "description": "a run id such as r0003"}}, "required": ["run"]});
    tools.push(json!({"name": "invntr_run", "description": "Run any installed, admitted instrument by name with an inputs object. Use invntr_instruments to inspect schemas or invntr_registry_install to add instruments.", "inputSchema": {"type": "object", "properties": {"instrument": {"type": "string"}, "inputs": {"type": "object", "default": {}}}, "required": ["instrument"]}}));
    tools.push(json!({"name": "invntr_registry_search", "description": "Search the Invntr instrument registry (https://instruments.invntr.dev) for verified scientific and engineering instruments.", "inputSchema": {"type": "object", "properties": {"query": {"type": "string", "description": "search keywords or instrument name"}, "registry": {"type": "string", "description": "optional registry URL override"}}, "required": ["query"]}}));
    tools.push(json!({"name": "invntr_registry_install", "description": "Download, verify signature and fingerprint, unpack an instrument from the registry into this lab, and optionally admit it in the sandbox (admit defaults to true).", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "instrument name, or name@version"}, "replace": {"type": "boolean", "default": false}, "admit": {"type": "boolean", "default": true, "description": "build and run its known-answer selftest in the sandbox immediately"}, "registry": {"type": "string"}}, "required": ["name"]}}));
    tools.push(json!({"name": "invntr_registry_verify", "description": "Claim and verify open registry jobs in a throwaway sandboxed lab (local CPU only, 0 LLM tokens) to earn household verification credits.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "optional instrument name filter"}, "max_jobs": {"type": "integer", "default": 1, "minimum": 1, "maximum": 10}, "registry": {"type": "string"}}}}));
    tools.push(json!({"name": "invntr_registry_attack", "description": "Submit a reproducible counterexample (crash, nan_inf, determinism_break, or physical_falsification with source_citation) against a registry PR.", "inputSchema": {"type": "object", "properties": {"pr_id": {"type": "string", "description": "pull request id"}, "kind": {"type": "string", "enum": ["crash", "nan_inf", "determinism_break", "physical_falsification"]}, "falsifying_case": {"type": "object", "description": "selftest-format counterexample: {inputs: {...}, expect?: {...}}"}, "source_citation": {"type": "string"}, "invariant_kind": {"type": "string"}, "model_family": {"type": "string"}, "report": {"type": "string"}, "registry": {"type": "string"}}, "required": ["pr_id", "kind", "falsifying_case"]}}));
    tools.push(json!({"name": "invntr_instruments", "description": "List every instrument: version, admission, schema, typical duration, and broken folders with their errors.", "inputSchema": {"type": "object", "properties": {}}}));
    tools.push(json!({"name": "invntr_selftest", "description": "Run an instrument's selftest cases against their known answers. Pass: the instrument is admitted for its current files. Fail: it is refused until fixed.", "inputSchema": {"type": "object", "properties": {"instrument": {"type": "string"}}, "required": ["instrument"]}}));
    tools.push(json!({"name": "invntr_journal", "description": "The latest runs, newest last: id, kind, instrument, status, key values.", "inputSchema": {"type": "object", "properties": {"last": {"type": "integer", "default": 20}, "instrument": {"type": "string"}}}}));
    tools.push(json!({"name": "invntr_show", "description": "One run's full record: inputs, values, files with hashes, log hash, errors.", "inputSchema": run_arg}));
    tools.push(json!({"name": "invntr_replay", "description": "Run a journalled run again with the same inputs and input files, and compare outputs.", "inputSchema": run_arg}));
    tools.push(json!({"name": "invntr_file", "description": "Read a file a run produced (text, or an image), or its log with file \"log\".", "inputSchema": {"type": "object", "properties": {"run": {"type": "string"}, "file": {"type": "string"}}, "required": ["run", "file"]}}));
    tools.push(json!({"name": "invntr_import", "description": "Bring files from disk (a use case's inputs) into the lab as a journalled import run; later runs use them as \"@<run>/<name>\".", "inputSchema": {"type": "object", "properties": {"paths": {"type": "array", "items": {"type": "string"}}, "note": {"type": "string"}}, "required": ["paths"]}}));
    tools.push(json!({"name": "invntr_study", "description": "Group runs into a study: one question (\"size a robot arm\", \"does the bracket hold\") and the runs that answer it, so a person sees them together in the window. Adds the runs to the study, making it when new; a note says what the study asks.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}, "runs": {"type": "array", "items": {"type": "string"}}, "note": {"type": "string"}}, "required": ["name", "runs"]}}));
    tools.push(json!({"name": "invntr_sweep", "description": "Run one instrument many times from base inputs: over a grid (every combination of the listed values) and/or random draws (uniform or normal, with count and seed: the same seed gives the same draws). Paths are dotted into inputs and lists (study.thickness, precompressions.0). Every member is an ordinary journalled run; the sweep is one record with the members' ids, a table of varied inputs and collected readings, statistics (count, min, max, mean, sd, 5/50/95th percentiles) and the fraction meeting a criterion. Failed members are counted.", "inputSchema": {"type": "object", "properties": {
        "instrument": {"type": "string"},
        "base": {"type": "object", "description": "base inputs (on top of base_run's, if given)"},
        "base_run": {"type": "string", "description": "a run id whose inputs are the base"},
        "grid": {"type": "object", "description": "path -> list of values, or {\"from\", \"to\", \"n\"}"},
        "random": {"type": "object", "description": "path -> {\"uniform\": [low, high]} or {\"normal\": [mean, sd]}"},
        "count": {"type": "integer", "description": "random draws per grid point"},
        "seed": {"type": "integer", "default": 0},
        "collect": {"type": "array", "items": {"type": "string"}, "description": "readings to collect: dotted paths, * for one segment (cases.*.natural_frequency_Hz)"},
        "within": {"type": "array", "items": {"type": "object"}, "description": "criteria {\"path\", \"min\", \"max\"}; a member meets them when every one holds"},
        "jobs": {"type": "integer", "default": 1, "description": "members run at once"},
        "study": {"type": "string", "description": "put the sweep and its members in this study"}}, "required": ["instrument"]}}));
    tools.push(json!({"name": "invntr_calibrate", "description": "Fit chosen inputs of one instrument so that its outputs match measurements. SLOW: blocks until done. Every trial is an ordinary journalled run that names the calibration; runs are cached by their inputs; the lab counts every run against max_runs before starting it (a spec whose base point, first simplex and validation cannot fit is refused before any run). Bounded Nelder-Mead in [0,1] coordinates (log where asked), from the base point or the best of seeded random starts. Result: one calibration record: fitted values (values.fitted, for @run:fitted.<name>), misfit before (base) and after, a band per parameter (where the misfit stays within band_factor of its minimum: a slice, or a profile with the others re-fitted for those listed in profile), correlations from the misfit's curvature, validation comparisons evaluated with the fitted values but never fitted, predicted_vs_measured.csv, trials.csv, plot.svg, warnings (at a bound, not pinned, trade-offs). Parameters: an input path (its name by default), tied paths {\"paths\": [p, {\"path\": q, \"times\": -1}]}, or a factor on comparisons' model curves {\"scale\": true, \"comparisons\": [...]}; \"comparisons\" limits a parameter to some comparisons (fit or validate, by name). A comparison: {name, inputs (set for its runs), model: {file: \"sweep.csv\" | table: \"sweep\" | reading: \"key\", x, y, where: {column: value}, scale: number or \"@run:key\"}, measured: {file: \"@rNNNN/frf.csv\", x, y, where, x_range} | {points: [[x, y]]} | {value} | {reading: \"@rNNNN:key\"}, metric: rms_log|rms_rel|rms|nrms, weight}. The model is interpolated on the measured x.", "inputSchema": {"type": "object", "properties": {
        "instrument": {"type": "string"},
        "base": {"type": "object", "description": "base inputs (on top of base_run's)"},
        "base_run": {"type": "string"},
        "parameters": {"type": "object", "description": "name -> {min, max, log, start, path | paths | scale, comparisons}"},
        "compare": {"type": "array", "items": {"type": "object"}, "description": "the comparisons fitted"},
        "validate": {"type": "array", "items": {"type": "object"}, "description": "comparisons evaluated before and after, never fitted"},
        "max_runs": {"type": "integer", "default": 200, "description": "the most runs the calibration may make (at most 5000); counted by the lab"},
        "max_iterations": {"type": "integer", "default": 200},
        "starts": {"type": "integer", "default": 0, "description": "seeded random starting points tried first (in parallel)"},
        "seed": {"type": "integer", "default": 0},
        "ftol": {"type": "number", "default": 0.001}, "xtol": {"type": "number", "default": 0.001},
        "band_factor": {"type": "number", "default": 1.1},
        "profile": {"type": "array", "items": {"type": "string"}, "description": "parameters whose band is a profile (the others re-fitted at each point)"},
        "profile_iterations": {"type": "integer", "default": 40},
        "jobs": {"type": "integer", "default": 4},
        "study": {"type": "string", "description": "put the calibration and its trials in this study"}}, "required": ["instrument", "parameters", "compare"]}}));
    tools.push(json!({"name": "invntr_stale", "description": "Which runs can no longer be taken at face value: made by an instrument whose files changed since, or fed (@run:key, @run/file) by a stale run. Also lists runs that cannot be checked.", "inputSchema": {"type": "object", "properties": {"runs": {"type": "array", "items": {"type": "string"}, "description": "only these runs (default: all)"}}}}));
    tools.push(json!({"name": "invntr_recipe_save", "description": "Write a study as a recipe: one JSON file another lab can run again. It holds the study's steps in order with their inputs as written, the references between steps, and the readings this lab got. A sweep is one step; imported files are copied beside the recipe. Share the file; the journal never leaves the lab.", "inputSchema": {"type": "object", "properties": {"study": {"type": "string"}, "file": {"type": "string", "description": "where to write it, e.g. harvester.json"}}, "required": ["study", "file"]}}));
    tools.push(json!({"name": "invntr_recipe_run", "description": "Run a recipe (another lab's study, or your own) in this lab. Every step is an ordinary journalled run with this lab's own admitted instruments, grouped in a study. The answer says, step by step, which readings agree with the recipe's and which differ. A step whose instrument is not admitted here is skipped with the reason; pass admit true to admit the needed instruments first.", "inputSchema": {"type": "object", "properties": {"file": {"type": "string"}, "study": {"type": "string", "description": "the study the runs go into (default: the recipe's name)"}, "admit": {"type": "boolean"}}, "required": ["file"]}}));
    tools.push(json!({"name": "invntr_report", "description": "Write a study as a Markdown report a person reads (report.md in the folder, each run's files beside it): the question, each run's title, verdict, key figures and tables, what fed it, its files and pictures, its run id, stale runs marked.", "inputSchema": {"type": "object", "properties": {"study": {"type": "string"}, "folder": {"type": "string"}}, "required": ["study", "folder"]}}));
    tools.push(json!({"name": "invntr_publish", "description": "Write a study as ONE self-contained HTML page (no network requests; inline data, scripts and 3D scenes) for people who will not open the lab: an interactive 3D hero scene (hologram or studio look), every reading, key figure and table cell clickable to a receipt (the run, its inputs as written and resolved, the chain of runs that fed it with the unit check of every hop, the known-answer cases its instrument passed, sandbox, replays, stale), sweeps as histograms, an optional Markdown narrative whose run ids open receipts. replay: true (or \"all\") replays the study's runs first, journalled as usual. Scenes beyond max_mb (default 15) are left out and listed.", "inputSchema": {"type": "object", "properties": {
        "study": {"type": "string"}, "out": {"type": "string", "description": "the page's path, .html"},
        "narrative": {"type": "string", "description": "a Markdown file to embed (its run ids become receipts; images next to it are embedded)"},
        "hero": {"type": "string", "description": "the run whose scene leads the page (default: the last solid run with a scene, else the last run with one)"},
        "max_mb": {"type": "number", "default": 15},
        "replay": {"description": "true or \"cited\": replay the study's ok runs (sweep members excepted) first; \"all\": members too"},
        "jobs": {"type": "integer", "default": 4, "description": "replays at once"}}, "required": ["study", "out"]}}));
    tools.push(json!({"name": "invntr_view", "description": "Write the human-readable lab page (instruments, journal, images) and return its path.", "inputSchema": {"type": "object", "properties": {}}}));
    let claim_props = json!({"type": "object", "properties": {
        "study": {"type": "string"}, "run": {"type": "string", "description": "the run the claim is tied to (rNNNN)"},
        "reading": {"type": "string", "description": "the dotted key of one number among the run's readings (measures.p_store, stats.measures.p_store.p5)"},
        "at_least": {"type": "number"}, "at_most": {"type": "number"},
        "within": {"description": "\"low:high\" or [low, high]; either side may be empty or null"},
        "unit": {"type": "string", "description": "the bound's unit; checked against the reading's unit, converted when of the same kind (µW into W), refused when not"},
        "text": {"type": "string", "description": "the claim in words, as a person would say it"}}, "required": ["study", "run", "reading", "text"]});
    tools.push(json!({"name": "invntr_claim", "description": "Record a claim about a study: what the designer asserts, tied to one reading of one run, with a bound (at_least, at_most or within). The kernel evaluates it at once (holds or fails on the record) and checks the bound's unit against the reading's. Journalled as a claim record; invntr_review attacks the study's claims.", "inputSchema": claim_props}));
    tools.push(json!({"name": "invntr_claims", "description": "A study's claims: each with its run and reading, the journalled value, its bound, whether it holds, its unit check, whether its run is stale, and the latest review's verdict on it.", "inputSchema": {"type": "object", "properties": {"study": {"type": "string"}}, "required": ["study"]}}));
    tools.push(json!({"name": "invntr_review", "description": "A blind review of a study's claims. SLOW: it runs a second AI for up to timeout_minutes (default 90) and blocks until it ends. The reviewer (default claude -p, model opus) gets a packet built from the lab only (the study's note, its claims, its runs as facts: no notes files, no logs) and reaches Invntr only through MCP, with no file, shell or web access; the lab enforces its budget (max_runs, a sweep counts its members; max_minutes of instrument time) and puts its runs in a new study \"Review of <study> (<date>)\". Its Attack Report is checked against the journal (run ids, quoted readings within 1 %), stored as a review record, and shown by invntr_publish.", "inputSchema": {"type": "object", "properties": {
        "study": {"type": "string"}, "model": {"type": "string", "default": "opus"},
        "reviewer": {"type": "string", "description": "a shell command that replaces the whole reviewer (gets the prompt on stdin; BENCH_REVIEW_MCP_CONFIG, BENCH_REVIEW_PACKET, BENCH_REVIEW_PROMPT name its files)"},
        "max_runs": {"type": "integer", "default": 40}, "max_minutes": {"type": "number", "default": 30}, "timeout_minutes": {"type": "number", "default": 90},
        "instruments": {"description": "the instruments the reviewer may use: a list, or \"all\" (default: those the study used)"},
        "max_usd": {"type": "number", "description": "passed to claude as --max-budget-usd"}}, "required": ["study"]}}));
    if let Some(s) = session {
        tools.retain(|t| t["name"].as_str().is_some_and(|n| review::allowed(s, n)));
        tools.push(json!({"name": review::BUDGET_TOOL, "description": "What the review has used and has left: runs (a sweep counts each member) and minutes of instrument time. The lab refuses calls past either.", "inputSchema": {"type": "object", "properties": {}}}));
    }
    Ok(tools)
}

fn call(lab: &Lab, params: &Value, session: Option<&Session>) -> Value {
    let name = canonical(params["name"].as_str().unwrap_or(""));
    let name = name.as_str();
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let reply = match session {
        Some(s) => review::dispatch(lab, s, name, &args),
        None => dispatch(lab, name, &args),
    };
    match reply {
        Ok((v, images, is_error)) => {
            if is_error {
                let err_msg = v["error"].as_str().unwrap_or("tool returned error");
                log_tool_error(lab, name, &args, err_msg, session.is_some());
            }
            let mut content = vec![json!({"type": "text", "text": serde_json::to_string_pretty(&v).unwrap()})];
            content.extend(images);
            json!({"content": content, "isError": is_error})
        }
        Err(e) => {
            let msg = format!("{e:#}");
            log_tool_error(lab, name, &args, &msg, session.is_some());
            let (hint, next_tool) = error_hint(&msg);
            let mut body = json!({"error": msg, "hint": hint});
            if let Some(nt) = next_tool {
                body["next_tool"] = json!(nt);
            }
            json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&body).unwrap()}], "isError": true})
        }
    }
}

fn tools_with_telemetry(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>) -> Result<Value> {
    let (good, _) = scan(&lab.instruments);
    let installed_instruments = good.len();
    let inline = session.is_some() || max_inline_tools.is_none_or(|cap| installed_instruments <= cap);
    let list = tools(lab, session, max_inline_tools)?;
    let inline_instruments = list.iter().filter(|t| t["name"].as_str().is_some_and(|n| n.starts_with("run_"))).count();
    let payload = json!({"tools": list});
    let schema_bytes = serde_json::to_string(&payload).map(|s| s.len()).unwrap_or(0);
    let est_tokens = schema_bytes.div_ceil(4);
    append_telemetry(
        lab,
        &json!({
            "ts": crate::lab::now(),
            "event": "tools_list",
            "tools_count": payload["tools"].as_array().map(|a| a.len()).unwrap_or(0),
            "installed_instruments": installed_instruments,
            "inline_instruments": inline_instruments,
            "collapsed": !inline,
            "schema_bytes": schema_bytes,
            "est_tokens": est_tokens,
            "review_mode": session.is_some(),
        }),
    );
    Ok(payload)
}

fn classify_error(msg: &str) -> &'static str {
    if msg.contains("no tool called") {
        "unknown_tool"
    } else if msg.contains("no instrument called") || msg.contains("not installed") {
        "uninstalled_instrument"
    } else if msg.contains("not admitted") || msg.contains("selftest") {
        "unadmitted_instrument"
    } else if msg.contains("unit") && (msg.contains("mismatch") || msg.contains("incompatible") || msg.contains("expected")) {
        "unit_mismatch"
    } else if msg.contains("budget") || msg.contains("may not use") || msg.contains("not allowed") {
        "budget_or_scope_refused"
    } else if msg.starts_with("pass \"") || msg.contains("missing") || msg.contains("invalid") {
        "invalid_arguments"
    } else {
        "execution_error"
    }
}

fn log_tool_error(lab: &Lab, tool: &str, args: &Value, msg: &str, review_mode: bool) {
    let instrument = tool
        .strip_prefix("run_")
        .map(str::to_string)
        .or_else(|| args["instrument"].as_str().map(str::to_string));
    let mut rec = json!({
        "ts": crate::lab::now(),
        "event": "tool_error",
        "tool": tool,
        "category": classify_error(msg),
        "error": msg,
        "review_mode": review_mode,
    });
    if let Some(inst) = instrument {
        rec["instrument"] = json!(inst);
    }
    append_telemetry(lab, &rec);
}

fn append_telemetry(lab: &Lab, rec: &Value) {
    let path = lab.root.join("mcp_telemetry.jsonl");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", rec);
    }
}

fn error_hint(msg: &str) -> (&'static str, Option<&'static str>) {
    if msg.contains("no instrument called") || msg.contains("not installed") {
        ("search or install this instrument from the registry first (admit: true runs its known answers in the sandbox)", Some("invntr_registry_install"))
    } else if msg.contains("no tool called") {
        ("call tools/list to see available tools, or use invntr_run with an installed instrument name", Some("invntr_instruments"))
    } else if msg.contains("invntr_run takes only") {
        ("call invntr_run with {\"instrument\": name, \"inputs\": {...}}; invntr_instruments shows each instrument's inputs and version", Some("invntr_instruments"))
    } else if msg.contains("no run called") {
        ("call invntr_journal to see valid run ids in this lab", Some("invntr_journal"))
    } else {
        ("check the tool's inputSchema or call invntr_instruments for schemas and units", None)
    }
}

pub type Reply = (Value, Vec<Value>, bool);

/// A tool's current name: the lab was called Bench, and an agent set up then still calls `bench_journal`
/// and the rest. Those names keep working; the tool list shows only the `invntr_` ones.
pub fn canonical(name: &str) -> String {
    match name.strip_prefix("bench_") {
        Some(rest) => format!("invntr_{rest}"),
        None => name.to_string(),
    }
}

pub fn dispatch(lab: &Lab, name: &str, args: &Value) -> Result<Reply> {
    if let Some(inst) = name.strip_prefix("run_") {
        let inst = instrument::find(&lab.instruments, inst)?;
        let rec = run::execute(lab, &inst, args, Plan::default())?;
        let images = images(lab, &rec);
        let err = rec["status"] != "ok";
        return Ok((summary(&rec), images, err));
    }
    match name {
        "invntr_run" => {
            let inst_name = args["instrument"].as_str().context("pass \"instrument\"")?;
            let inst = instrument::find(&lab.instruments, inst_name)?;
            stray_run_args(&inst, args)?;
            let inputs = args.get("inputs").cloned().unwrap_or_else(|| json!({}));
            let rec = run::execute(lab, &inst, &inputs, Plan::default())?;
            let images = images(lab, &rec);
            let err = rec["status"] != "ok";
            Ok((summary(&rec), images, err))
        }
        "invntr_registry_search" => {
            let q = args["query"].as_str().context("pass \"query\"")?;
            let reg = args["registry"].as_str().map(String::from);
            Ok((crate::registry::search(q, reg)?, vec![], false))
        }
        "invntr_registry_install" => {
            let what = args["name"].as_str().context("pass \"name\"")?;
            let replace = args["replace"] == true;
            let admit = args.get("admit").and_then(Value::as_bool).unwrap_or(true);
            let reg = args["registry"].as_str().map(String::from);
            let mut out = crate::registry::install(what, &lab.instruments, replace, reg)?;
            let mut is_err = false;
            if admit {
                let installed_name = out["installed"].as_str().unwrap_or(what.split('@').next().unwrap_or(what));
                let inst = instrument::find(&lab.instruments, installed_name)?;
                let adm = run::admit(lab, &inst)?;
                is_err = adm["admitted"] != true;
                out["admission"] = adm;
            }
            Ok((out, vec![], is_err))
        }
        "invntr_registry_verify" => {
            let only = args["name"].as_str().map(String::from);
            let max_jobs = args["max_jobs"].as_u64().unwrap_or(1).clamp(1, 10) as usize;
            let reg = args["registry"].as_str().map(String::from);
            Ok((crate::registry::verify(only, max_jobs, reg)?, vec![], false))
        }
        "invntr_registry_attack" => {
            let pr_id = args["pr_id"].as_str().map(String::from).or_else(|| args["pr_id"].as_i64().map(|n| n.to_string())).context("pass \"pr_id\"")?;
            let reg = args["registry"].as_str().map(String::from);
            Ok((crate::registry::attack(&pr_id, args, reg)?, vec![], false))
        }
        "invntr_instruments" => Ok((crate::list(lab)?, vec![], false)),
        "invntr_selftest" => {
            let i = instrument::find(&lab.instruments, args["instrument"].as_str().context("pass \"instrument\"")?)?;
            let r = run::admit(lab, &i)?;
            let err = r["admitted"] != true;
            Ok((r, vec![], err))
        }
        "invntr_journal" => {
            let n = args["last"].as_u64().unwrap_or(20) as usize;
            let j: Vec<Value> = lab.journal()?.into_iter().filter(|r| args["instrument"].as_str().is_none_or(|i| r["instrument"] == i)).collect();
            let start = j.len().saturating_sub(n);
            Ok((json!(j[start..].iter().map(summary).collect::<Vec<_>>()), vec![], false))
        }
        "invntr_show" => Ok((lab.find_run(args["run"].as_str().context("pass \"run\"")?)?, vec![], false)),
        "invntr_replay" => {
            let r = run::replay(lab, args["run"].as_str().context("pass \"run\"")?)?;
            let err = r["status"] != "ok";
            Ok((r, vec![], err))
        }
        "invntr_file" => {
            let rec = lab.find_run(args["run"].as_str().context("pass \"run\"")?)?;
            let file = args["file"].as_str().context("pass \"file\"")?;
            let hash = if file == "log" { rec["log"].as_str() } else { rec["files"][file].as_str() };
            let hash = hash.with_context(|| format!("run {} has no file {file:?}", rec["id"]))?;
            let bytes = std::fs::read(lab.object(hash))?;
            if file.ends_with(".png") {
                return Ok((json!({"file": file, "bytes": bytes.len()}), vec![json!({"type": "image", "mimeType": "image/png", "data": base64(&bytes)})], false));
            }
            let text = String::from_utf8_lossy(&bytes);
            let cut: String = text.chars().take(60_000).collect();
            Ok((json!({"file": file, "bytes": bytes.len(), "truncated": cut.len() < text.len(), "text": cut}), vec![], false))
        }
        "invntr_import" => {
            let paths: Vec<std::path::PathBuf> = args["paths"].as_array().context("pass \"paths\"")?.iter().filter_map(|p| p.as_str().map(Into::into)).collect();
            Ok((summary(&run::import(lab, &paths, args["note"].as_str().unwrap_or(""))?), vec![], false))
        }
        "invntr_study" => {
            let runs: Vec<String> = args["runs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            Ok((lab.add_to_study(args["name"].as_str().context("pass \"name\"")?, &runs, args["note"].as_str())?, vec![], false))
        }
        "invntr_sweep" => {
            let rec = crate::sweep::sweep(lab, args, false)?;
            let err = rec["status"] != "ok";
            Ok((crate::sweep::summary(&rec), vec![], err))
        }
        "invntr_calibrate" => {
            let rec = crate::calibrate::calibrate(lab, args, false)?;
            let err = rec["status"] != "ok";
            Ok((crate::calibrate::summary(&rec), vec![], err))
        }
        "invntr_stale" => {
            let only: Vec<String> = args["runs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            Ok((crate::stale::report(lab, if only.is_empty() { None } else { Some(&only) })?, vec![], false))
        }
        "invntr_recipe_save" => Ok((crate::recipe::save(lab, args["study"].as_str().context("pass \"study\"")?, std::path::Path::new(args["file"].as_str().context("pass \"file\"")?))?, vec![], false)),
        "invntr_recipe_run" => {
            let opt = crate::recipe::Options { study: args["study"].as_str().map(String::from), admit: args["admit"] == true };
            let out = crate::recipe::run_file(lab, std::path::Path::new(args["file"].as_str().context("pass \"file\"")?), &opt)?;
            let bad = out["summary"]["differ"] != 0 || out["summary"]["failed"] != 0;
            Ok((out, vec![], bad))
        }
        "invntr_report" => {
            let folder = std::path::PathBuf::from(args["folder"].as_str().context("pass \"folder\"")?);
            Ok((crate::report::write(lab, args["study"].as_str().context("pass \"study\"")?, &folder)?, vec![], false))
        }
        "invntr_publish" => {
            let (study, out, opt) = crate::publish::from_mcp(args)?;
            Ok((crate::publish::write(lab, &study, &out, &opt)?, vec![], false))
        }
        "invntr_view" => Ok((json!({"page": view::write(lab)?.to_string_lossy()}), vec![], false)),
        "invntr_claim" => {
            let rec = crate::claim::record(lab, &crate::claim::spec_from_mcp(args))?;
            let err = rec["status"] != "ok";
            Ok((summary(&rec), vec![], err))
        }
        "invntr_claims" => Ok((crate::claim::list(lab, args["study"].as_str().context("pass \"study\"")?)?, vec![], false)),
        "invntr_review" => {
            let (study, opt) = review::from_mcp(args)?;
            let r = review::run(lab, &study, &opt)?;
            let err = r["status"] != "ok";
            Ok((r, vec![], err))
        }
        _ => anyhow::bail!("no tool called {name}; tools/list shows them"),
    }
}

/// `invntr_run` takes `instrument` and `inputs`, nothing else. A client moving from a remembered
/// `run_<name>` schema to the meta-tool often sends the inputs beside `instrument`, or a `version`
/// it remembers; ignoring them would run the instrument on its defaults, or on another version, and
/// answer "ok". Refused before anything runs, saying where the inputs go and which version is here.
fn stray_run_args(inst: &instrument::Instrument, args: &Value) -> Result<()> {
    let stray: Vec<&str> = args.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).filter(|k| *k != "instrument" && *k != "inputs").collect();
    if stray.is_empty() {
        return Ok(());
    }
    let mut msg = format!(
        "invalid arguments: invntr_run takes only \"instrument\" and \"inputs\", and was also given {}; nothing ran. Put {}'s inputs inside \"inputs\": {{\"instrument\": \"{}\", \"inputs\": {{...}}}}",
        stray.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", "),
        inst.name,
        inst.name
    );
    if stray.contains(&"version") {
        msg += &format!(
            ". This lab has {} version {} and runs only that one; to use another version, install it with invntr_registry_install (\"{}@<version>\")",
            inst.name,
            inst.version(),
            inst.name
        );
    }
    anyhow::bail!("{msg}")
}

/// The part of a record worth reading: no hashes except where they identify outputs.
pub fn summary(rec: &Value) -> Value {
    let mut s = json!({"id": rec["id"], "run": rec["id"], "kind": rec["kind"], "instrument": rec["instrument"], "status": rec["status"]});
    for k in ["study", "inputs", "values", "duration_s", "error", "errors", "hint", "stderr_tail", "parent"] {
        if !rec[k].is_null() {
            s[k] = rec[k].clone();
        }
    }
    // What the kernel did with each reference's unit: never only in the journal.
    if rec["units"].as_array().is_some_and(|a| !a.is_empty()) {
        s["units"] = rec["units"].clone();
    }
    if let Some(f) = rec["files"].as_object() {
        s["files"] = json!(f.keys().collect::<Vec<_>>());
    }
    s
}

fn images(lab: &Lab, rec: &Value) -> Vec<Value> {
    let mut v = vec![];
    for (name, h) in rec["files"].as_object().into_iter().flatten() {
        if name.ends_with(".png") && v.len() < 2 {
            if let Ok(b) = std::fs::read(lab.object(h.as_str().unwrap_or(""))) {
                if b.len() < 1_500_000 {
                    v.push(json!({"type": "image", "mimeType": "image/png", "data": base64(&b)}));
                }
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_lab(tag: &str) -> Lab {
        let base = std::env::temp_dir().join(format!("invntr-mcp-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lab");
        let instruments = base.join("instruments");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&instruments).unwrap();
        Lab::open(root, instruments).unwrap()
    }

    #[test]
    fn telemetry_logs_tools_list_and_wrong_tool_errors() {
        let lab = temp_lab("telemetry");
        let list = tools_with_telemetry(&lab, None, Some(20)).unwrap();
        assert!(list["tools"].as_array().unwrap().len() >= 20);

        let err1 = call(&lab, &json!({"name": "nonexistent_mcp_tool", "arguments": {}}), None);
        assert_eq!(err1["isError"], true);

        let err2 = call(&lab, &json!({"name": "invntr_run", "arguments": {"instrument": "ghost_solver", "inputs": {}}}), None);
        assert_eq!(err2["isError"], true);

        let raw = std::fs::read_to_string(lab.root.join("mcp_telemetry.jsonl")).unwrap();
        let rows: Vec<Value> = raw.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(rows.len(), 3);

        assert_eq!(rows[0]["event"], "tools_list");
        assert!(rows[0]["schema_bytes"].as_u64().unwrap() > 1000);
        assert!(rows[0]["est_tokens"].as_u64().unwrap() > 250);
        assert_eq!(rows[0]["collapsed"], false);

        assert_eq!(rows[1]["event"], "tool_error");
        assert_eq!(rows[1]["tool"], "nonexistent_mcp_tool");
        assert_eq!(rows[1]["category"], "unknown_tool");

        assert_eq!(rows[2]["event"], "tool_error");
        assert_eq!(rows[2]["tool"], "invntr_run");
        assert_eq!(rows[2]["instrument"], "ghost_solver");
        assert_eq!(rows[2]["category"], "uninstalled_instrument");

        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A stale client that sends a run's inputs beside "instrument", or a version it remembers,
    /// is refused before anything runs (nothing journalled), not run on defaults or another version.
    #[test]
    fn invntr_run_refuses_arguments_outside_inputs() {
        let lab = temp_lab("stray-args");
        let dir = lab.instruments.join("lin");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = json!({"name": "lin", "version": "2", "command": ["python3", "{dir}/run.py"],
            "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}}},
            "selftest": [{"name": "k", "inputs": {"x": 2}, "expect": {"y": {"value": 2, "rel_tol": 0}}}]});
        std::fs::write(dir.join("instrument.json"), manifest.to_string()).unwrap();

        let flat = call(&lab, &json!({"name": "invntr_run", "arguments": {"instrument": "lin", "x": 5}}), None);
        assert_eq!(flat["isError"], true);
        let body: Value = serde_json::from_str(flat["content"][0]["text"].as_str().unwrap()).unwrap();
        let e = body["error"].as_str().unwrap();
        assert!(e.contains("\"x\"") && e.contains("inside \"inputs\"") && e.contains("nothing ran"), "{e}");
        assert_eq!(body["next_tool"], "invntr_instruments");

        let ver = call(&lab, &json!({"name": "invntr_run", "arguments": {"instrument": "lin", "version": "1", "inputs": {"x": 5}}}), None);
        let body: Value = serde_json::from_str(ver["content"][0]["text"].as_str().unwrap()).unwrap();
        let e = body["error"].as_str().unwrap();
        assert!(ver["isError"] == true && e.contains("lin version 2") && e.contains("invntr_registry_install"), "{e}");

        assert!(lab.journal().unwrap().is_empty(), "a refused call must not reach the run");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }
}
