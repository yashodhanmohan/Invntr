//! MCP over stdio (newline-delimited JSON-RPC 2.0). Every instrument becomes a `run_<name>` tool.
//! The instrument folder is rescanned on every request, so an instrument dropped in while the
//! server runs appears at once, and the client is told with `notifications/tools/list_changed`.
//! Nothing but protocol is ever written to stdout: instrument output goes to files.

use crate::instrument::{self, scan};
use crate::lab::{base64, Admission, Lab};
use crate::run::{self, typical_duration, Plan};
use crate::refusal::{need_str, Reason, Refusal};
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
    let mut catalogue = String::new();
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
        // The catalogue changed since the last request (an instrument added, edited, admitted or
        // revoked, here or by another process): the tool list may have changed with it.
        let now = catalogue_version(lab);
        if initialized && now != catalogue {
            send(&mut out, &json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}))?;
        }
        catalogue = now;

        if msg.get("id").is_none() {
            if msg["method"] == "notifications/initialized" {
                initialized = true;
            }
            continue;
        }
        if let Some(reply) = respond_at(lab, session, max_inline_tools, &msg, &catalogue) {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}

/// Where Invntr's own fields go in a result's `_meta` (the MCP key format: a prefix of dot-separated
/// labels and a slash, then a name). Every result carries the catalogue version; a tool result
/// that is an error carries the next step and the error's class as well.
pub const CATALOGUE_KEY: &str = "invntr.dev/catalogue_version";
pub const NEXT_STEP_KEY: &str = "invntr.dev/next_step";
pub const ERROR_CLASS_KEY: &str = "invntr.dev/error_class";
/// With an allowlist (`invntr mcp --allow=...`): the instruments this session may run, in the
/// `initialize` and `tools/list` results.
pub const ALLOWLIST_KEY: &str = "invntr.dev/allowlist";

/// The allowlist in one sentence, for the server's instructions and the run tool's description.
fn allowlist_sentence(a: &crate::allow::Allowlist) -> String {
    format!("This session may run only these instruments: {}. Every other instrument is shown (invntr_instruments marks each \"callable\") but is refused if called, installed or admitted; the list was set when the session started and no tool changes it.", a.names().join(", "))
}

/// The token figure in the telemetry is an estimate from the byte count, not a tokenizer count.
pub const EST_TOKENS_RULE: &str = "estimate: bytes / 4, rounded up; no tokenizer was run";

/// The reply to one request, as the exact line written to stdout (without its newline), or None
/// for a notification. Writes the request's telemetry row, with the reply's size in bytes.
#[cfg(test)]
pub fn respond(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>, msg: &Value) -> Option<String> {
    respond_at(lab, session, max_inline_tools, msg, &catalogue_version(lab))
}

/// The tools whose call can change the catalogue (they admit or install instruments): after one,
/// the version is computed again. Any other call answers with the version the request began with
/// (computing it reads every instrument's files, so it is done once per request).
const CHANGE_CATALOGUE: &[&str] = &["invntr_selftest", "invntr_registry_install", "invntr_recipe_run"];

/// `respond`, given the catalogue version computed when the request arrived.
pub fn respond_at(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>, msg: &Value, catalogue: &str) -> Option<String> {
    let id = msg.get("id").cloned()?;
    let method = msg["method"].as_str().unwrap_or("");
    let mut telemetry = None;
    let reply = match method {
        "initialize" => {
            let mut r = json!({
                // The version the client asks for when this server speaks it, else the newest it
                // speaks. (The specification: a server that does not support the requested version
                // MUST answer with another version it supports. It used to echo any string.)
                "protocolVersion": msg["params"]["protocolVersion"].as_str().filter(|v| PROTOCOL_VERSIONS.contains(v)).unwrap_or(PROTOCOL_VERSIONS[0]),
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "invntr", "version": env!("CARGO_PKG_VERSION")},
                "instructions": if session.is_some() { review::INSTRUCTIONS } else { INSTRUCTIONS },
            });
            // The session's allowlist, stated where a client looks first. Only with one: a server
            // without it answers exactly as before.
            if let Some(a) = &lab.allow {
                r["instructions"] = json!(format!("{} {}", r["instructions"].as_str().unwrap_or(""), allowlist_sentence(a)));
                r["_meta"][ALLOWLIST_KEY] = json!(a.names());
            }
            Ok(r)
        }
        "ping" => Ok(json!({})),
        "tools/list" => tools_list(lab, session, max_inline_tools, catalogue).map(|(r, t)| {
            telemetry = Some(t);
            r
        }),
        "tools/call" => {
            let (r, t) = call(lab, &msg["params"], session, catalogue);
            telemetry = Some(t);
            Ok(r)
        }
        _ => Err(anyhow::anyhow!("method not found: {method}")),
    };
    let resp = match reply {
        Ok(mut r) => {
            if r["_meta"][CATALOGUE_KEY].is_null() {
                r["_meta"][CATALOGUE_KEY] = json!(catalogue);
            }
            json!({"jsonrpc": "2.0", "id": id, "result": r})
        }
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{e:#}")}}),
    };
    let line = serde_json::to_string(&resp).unwrap_or_default();
    if let Some(mut t) = telemetry {
        t["reply_bytes"] = json!(line.len());
        t["est_tokens"] = json!(line.len().div_ceil(4));
        t["est_tokens_rule"] = json!(EST_TOKENS_RULE);
        append_telemetry(lab, &t);
    }
    Some(line)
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

/// The catalogue version: one value for the lab's instruments as a client sees them. It changes
/// when an instrument is added, removed or edited (its files' hash), when one is admitted or its
/// admission no longer matches (revoked), and when a folder becomes broken or is fixed; it does not
/// change otherwise (runs, studies, re-admitting the same files). The first 16 hex digits of a
/// SHA-256 over "name=hash:admitted|pending" for each instrument and "!folder" for each broken one,
/// sorted. A client holding an older value knows its tool list may be behind and can list again.
/// The MCP protocol versions this server speaks, newest first. It serves tools over stdio only
/// (initialize, tools/list, tools/call, notifications/tools/list_changed), and that part is the
/// same in these three. Newer versions are not listed until the server is checked against them.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

pub fn catalogue_version(lab: &Lab) -> String {
    let (good, bad) = scan(&lab.instruments);
    // An unreadable register counts as empty here: the value only has to change when it does.
    let register = lab.register().unwrap_or_else(|_| crate::lab::Register::default());
    let mut s: Vec<String> = good
        .iter()
        .map(|i| {
            let hash = i.hash().map_err(|e| format!("{e:#}"));
            let admitted = register.judge(&i.name, hash.as_deref().map_err(String::clone)) == Admission::Admitted;
            format!("{}={}:{}", i.name, hash.as_deref().unwrap_or("unbuilt"), if admitted { "admitted" } else { "pending" })
        })
        .collect();
    s.extend(bad.iter().map(|b| format!("!{}", b.folder)));
    // An allowlist changes what the catalogue says (which instruments are callable), so two
    // sessions with different lists see different versions. Without one, the value is as before.
    if let Some(a) = &lab.allow {
        s.push(format!("@allow={}", a.names().join(",")));
    }
    s.sort();
    crate::lab::sha256_hex(s.join(";").as_bytes())[..16].to_string()
}

fn tools(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>) -> Result<Vec<Value>> {
    let (good, _) = scan(&lab.instruments);
    let register = lab.register()?;
    let journal = lab.journal()?;
    let mut tools = vec![];
    // With an allowlist, only its instruments get a run_<name> tool (a listed tool is one a client
    // may call); the catalogue (invntr_instruments) still shows every instrument.
    let listed: Vec<&instrument::Instrument> = good.iter().filter(|i| lab.allow.as_ref().is_none_or(|a| a.permits(&i.name))).collect();
    let inline = session.is_some() || max_inline_tools.is_none_or(|cap| listed.len() <= cap);
    if inline {
        for i in listed {
            // Admitted only when there is an admission and it is for these exact files (an
            // unbuilt instrument with no admission was once described as "Admitted.").
            let hash = i.hash();
            let compiled = hash.as_ref().err().and_then(Refusal::of).is_some_and(|r| r.reason.unclosed_code().is_some());
            let admitted = register.judge(&i.name, hash.as_deref().map_err(|e| format!("{e:#}"))) == Admission::Admitted;
            let mut desc = format!("Instrument {} v{}. {}", i.name, i.version(), i.summary());
            if let Some(e) = i.manifest["estimate_s"].as_f64() {
                desc += &format!(" Manifest estimate: ~{e} s.");
            }
            if let Some((d, n)) = typical_duration(&journal, &i.name) {
                desc += &format!(" Typical: {d:.1} s over {n} runs.");
            }
            desc += if admitted {
                " Admitted."
            } else if compiled {
                " REFUSED: its folder holds files its fingerprint cannot vouch for (compiled Python, a link, a pipe, or a file in a skipped folder); it cannot run until a person deletes or replaces them (invntr_instruments names them)."
            } else {
                " NOT admitted: call invntr_selftest first."
            };
            tools.push(json!({"name": format!("run_{}", i.name), "description": desc, "inputSchema": i.mcp_schema()}));
        }
    }
    let run_arg = json!({"type": "object", "properties": {"run": {"type": "string", "description": "a run id such as r0003"}}, "required": ["run"]});
    let mut run_desc = "Run any installed, admitted instrument by name with an inputs object. invntr_instruments with {\"instrument\": name} gives one instrument's inputs (without it, every instrument's: a long reply); invntr_registry_install adds instruments.".to_string();
    if let Some(a) = &lab.allow {
        run_desc = format!("{run_desc} {}", allowlist_sentence(a));
    }
    tools.push(json!({"name": "invntr_run", "description": run_desc, "inputSchema": {"type": "object", "properties": {"instrument": {"type": "string"}, "inputs": {"type": "object", "default": {}}}, "required": ["instrument"]}}));
    tools.push(json!({"name": "invntr_registry_search", "description": "Search the Invntr instrument registry (https://instruments.invntr.dev) for verified scientific and engineering instruments. Results are short; full: true gives one instrument's whole record.", "inputSchema": {"type": "object", "properties": {"query": {"type": "string", "description": "search keywords or instrument name"}, "full": {"type": "boolean", "description": "query is an exact name"}, "registry": {"type": "string", "description": "optional registry URL override"}}, "required": ["query"]}}));
    tools.push(json!({"name": "invntr_registry_install", "description": "Download, verify signature and fingerprint, unpack an instrument from the registry into this lab, and optionally admit it in the sandbox (admit defaults to true).", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "instrument name, or name@version"}, "replace": {"type": "boolean", "default": false}, "admit": {"type": "boolean", "default": true, "description": "build and run its known-answer selftest in the sandbox immediately"}, "registry": {"type": "string"}}, "required": ["name"]}}));
    tools.push(json!({"name": "invntr_registry_verify", "description": "Claim and verify open registry jobs in a throwaway sandboxed lab (local CPU only, 0 LLM tokens) to earn household verification credits.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "optional instrument name filter"}, "max_jobs": {"type": "integer", "default": 1, "minimum": 1, "maximum": 10}, "registry": {"type": "string"}}}}));
    tools.push(json!({"name": "invntr_registry_attack", "description": "Submit a reproducible counterexample (crash, nan_inf, determinism_break, or physical_falsification with source_citation) against a registry PR.", "inputSchema": {"type": "object", "properties": {"pr_id": {"type": "string", "description": "pull request id"}, "kind": {"type": "string", "enum": ["crash", "nan_inf", "determinism_break", "physical_falsification"]}, "falsifying_case": {"type": "object", "description": "selftest-format counterexample: {inputs: {...}, expect?: {...}}"}, "source_citation": {"type": "string"}, "invariant_kind": {"type": "string"}, "model_family": {"type": "string"}, "report": {"type": "string"}, "registry": {"type": "string"}}, "required": ["pr_id", "kind", "falsifying_case"]}}));
    tools.push(json!({"name": "invntr_instruments", "description": "List every instrument: version, admission, schema, typical duration, and broken folders with their errors. Pass instrument for one instrument's entry only (a much smaller reply).", "inputSchema": {"type": "object", "properties": {"instrument": {"type": "string", "description": "only this instrument"}}}}));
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

/// One tool call: the result, and its telemetry row (written by `respond` once the reply's size is
/// known). An error result's text body (an object) keeps every field it had and gains `next_step`
/// (the tool to call next and its arguments) and `catalogue_version`; the same next step and the
/// error's class are in the result's `_meta`.
fn call(lab: &Lab, params: &Value, session: Option<&Session>, catalogue_before: &str) -> (Value, Value) {
    let name = canonical(params["name"].as_str().unwrap_or(""));
    let name = name.as_str();
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let reply = match session {
        Some(s) => review::dispatch(lab, s, name, &args),
        // The allowlist first: a call outside it is refused as that, before the instrument is
        // looked up, so its next step is never one the list would refuse too.
        None => allow_gate(lab, name, &args).and_then(|()| dispatch(lab, name, &args)),
    };
    let (mut body, images, is_error, err) = match reply {
        Ok((v, images, is_error)) => (v, images, is_error, None),
        Err(e) => {
            let msg = format!("{e:#}");
            let (hint, next_tool) = error_hint(&msg);
            let mut body = json!({"error": msg, "hint": hint});
            if let Some(nt) = next_tool {
                // The older field, kept for clients that read it; `next_step` is the one to follow.
                body["next_tool"] = json!(nt);
            }
            (body, vec![], true, Some(e))
        }
    };
    // After the call: a selftest or an install changes the catalogue.
    let catalogue = if CHANGE_CATALOGUE.contains(&name) { catalogue_version(lab) } else { catalogue_before.to_string() };
    let instrument = instrument_of(lab, name, &args, &body);
    let mut meta = json!({CATALOGUE_KEY: catalogue});
    let mut rec = json!({
        "ts": crate::lab::now(),
        "event": if is_error { "tool_error" } else { "tool_call" },
        "pid": std::process::id(),
        "tool": name,
        "review_mode": session.is_some(),
        "catalogue_version": catalogue,
    });
    if let Some(i) = &instrument {
        rec["instrument"] = json!(i);
    }
    if is_error {
        let f = failure(lab, session, name, &args, &body, err.as_ref(), instrument.as_deref());
        rec["category"] = json!(f.category());
        rec["error_class"] = json!(f.class);
        rec["reason"] = json!(f.reason);
        rec["error"] = json!(body["error"].as_str().unwrap_or("tool returned error"));
        rec["next_step_tool"] = f.step["tool"].clone();
        if body.is_object() {
            body["next_step"] = f.step.clone();
            body["catalogue_version"] = json!(catalogue);
        }
        meta[NEXT_STEP_KEY] = f.step;
        meta[ERROR_CLASS_KEY] = json!(f.class);
    }
    rec["schemas"] = json!(schema_count(name, &body));
    if name == "invntr_registry_search" {
        rec["query"] = args["query"].clone();
        if let Some(r) = body["results"].as_array() {
            rec["results"] = json!(r.len());
        }
    }
    let mut content = vec![json!({"type": "text", "text": serde_json::to_string_pretty(&body).unwrap()})];
    content.extend(images);
    (json!({"content": content, "isError": is_error, "_meta": meta}), rec)
}

/// The `tools/list` result and its telemetry row.
fn tools_list(lab: &Lab, session: Option<&Session>, max_inline_tools: Option<usize>, catalogue: &str) -> Result<(Value, Value)> {
    let (good, _) = scan(&lab.instruments);
    let installed_instruments = good.len();
    let listed = good.iter().filter(|i| lab.allow.as_ref().is_none_or(|a| a.permits(&i.name))).count();
    let inline = session.is_some() || max_inline_tools.is_none_or(|cap| listed <= cap);
    let list = tools(lab, session, max_inline_tools)?;
    let inline_instruments = list.iter().filter(|t| t["name"].as_str().is_some_and(|n| n.starts_with("run_"))).count();
    let tools_count = list.len();
    let mut payload = json!({"tools": list, "_meta": {CATALOGUE_KEY: catalogue}});
    if let Some(a) = &lab.allow {
        payload["_meta"][ALLOWLIST_KEY] = json!(a.names());
    }
    // Measured as in 0.2.3: {"tools": [...]} without _meta. The whole reply is `reply_bytes`.
    let schema_bytes = serde_json::to_string(&json!({"tools": payload["tools"]})).map(|s| s.len()).unwrap_or(0);
    let rec = json!({
        "ts": crate::lab::now(),
        "event": "tools_list",
        "pid": std::process::id(),
        "tools_count": tools_count,
        "installed_instruments": installed_instruments,
        "inline_instruments": inline_instruments,
        "schemas": inline_instruments,
        "collapsed": !inline,
        "max_inline_tools": max_inline_tools,
        "schema_bytes": schema_bytes,
        "review_mode": session.is_some(),
        "catalogue_version": catalogue,
    });
    let mut rec = rec;
    if let Some(a) = &lab.allow {
        rec["allowlist"] = json!(a.names().len());
        rec["allowlisted_installed"] = json!(listed);
    }
    Ok((payload, rec))
}

/// How many instruments' input schemas a tool result carries: `invntr_instruments` gives one per
/// instrument listed; `invntr_registry_search` one per whole record (`full: true`, records with
/// their known-answer cases), none for the short forms (their inputs are one line each, without
/// descriptions). Other results carry none.
fn schema_count(tool: &str, body: &Value) -> usize {
    let with = |a: Option<&Vec<Value>>, key: &str| a.into_iter().flatten().filter(|x| !x[key].is_null()).count();
    match tool {
        "invntr_instruments" => with(body["instruments"].as_array(), "inputs"),
        "invntr_registry_search" => with(body["results"].as_array(), "selftests"),
        _ => 0,
    }
}

/// The instrument a call was about, when there is one.
fn instrument_of(lab: &Lab, tool: &str, args: &Value, body: &Value) -> Option<String> {
    if let Some(i) = tool.strip_prefix("run_") {
        return Some(i.to_string());
    }
    if tool == "invntr_registry_install" {
        return body["installed"].as_str().or(args["name"].as_str()).map(|n| n.split('@').next().unwrap_or(n).to_string());
    }
    if let Some(i) = args["instrument"].as_str() {
        return Some(i.to_string());
    }
    if let Some(i) = body["of"].as_str() {
        return Some(i.to_string());
    }
    if tool == "invntr_replay" {
        return args["run"].as_str().and_then(|r| lab.find_run(r).ok()).and_then(|r| r["instrument"].as_str().map(String::from));
    }
    None
}

/// Why a call failed, sorted for counting (issue 9), and the next step to take.
///
/// `class` is one of:
///   - "unknown_target": the call named a tool or an instrument this lab does not have;
///   - "not_allowed": a well-formed call the lab will not carry out (the instrument is not
///     admitted, or was edited since; a blind review's scope or budget);
///   - "invalid_input": the arguments or inputs failed the checks (missing, misplaced, unknown or
///     out-of-schema inputs, a unit mismatch, a run id the journal does not have);
///   - "execution_error": the call was carried out and failed (an instrument's error, a failed
///     selftest, the registry unreachable, anything else).
/// `reason` is finer. `step` is {"tool", "arguments", "why"}, and for an instrument that must pass
/// its selftest first, "then": the original call to make again after it.
struct Failure {
    class: &'static str,
    reason: &'static str,
    step: Value,
}

impl Failure {
    /// The older `category` values of the telemetry, kept for anything that counts them.
    fn category(&self) -> &'static str {
        match self.reason {
            "unknown_tool" => "unknown_tool",
            "unknown_instrument" => "uninstalled_instrument",
            "not_admitted" | "revoked" | "compiled_python" | "symbolic_link" | "not_a_regular_file" | "unreadable_folder" | "python_outside_folder" | "unfingerprinted_file" => "unadmitted_instrument",
            "unit_mismatch" => "unit_mismatch",
            "review_scope" | "review_budget" => "budget_or_scope_refused",
            "outside_allowlist" => "outside_allowlist",
            "invalid_inputs" | "missing_argument" | "stray_arguments" | "unknown_run" => "invalid_arguments",
            _ => "execution_error",
        }
    }
}

fn step(tool: &str, arguments: Value, why: &str) -> Value {
    json!({"tool": tool, "arguments": arguments, "why": why})
}

fn failure(lab: &Lab, session: Option<&Session>, tool: &str, args: &Value, body: &Value, err: Option<&anyhow::Error>, inst: Option<&str>) -> Failure {
    let review = session.is_some();
    let f = |class, reason, step| Failure { class, reason, step };
    let list_one = |why: &str| match inst {
        Some(i) => step("invntr_instruments", json!({"instrument": i}), why),
        None => step("invntr_instruments", json!({}), why),
    };
    if let Some(r) = err.and_then(Refusal::of) {
        return match r.reason {
            Reason::UnknownTool => f("unknown_target", "unknown_tool", step("invntr_instruments", json!({}),
                "this server has no tool by that name. invntr_instruments lists the instruments; invntr_run runs any admitted one by name; tools/list gives the current tools")),
            Reason::UnknownInstrument if review => f("unknown_target", "unknown_instrument", step("invntr_instruments", json!({}), "this lab has no instrument by that name; these are the ones this review may use")),
            Reason::UnknownInstrument if tool == "invntr_registry_search" => f("unknown_target", "unknown_instrument", step("invntr_registry_search", json!({"query": r.subject}),
                "the registry has no instrument by exactly that name: search without full, and take a name from the results")),
            // Off the session's allowlist too: installing it would be refused, so the step is the catalogue.
            Reason::UnknownInstrument if lab.allow.as_ref().is_some_and(|a| !a.permits(&r.subject)) => f("unknown_target", "unknown_instrument", step("invntr_instruments", json!({}),
                "this lab has no instrument by that name, and it is not on this session's allowlist either; invntr_instruments marks the ones this session may use \"callable\"")),
            Reason::UnknownInstrument => f("unknown_target", "unknown_instrument", step("invntr_registry_install", json!({"name": r.subject, "admit": true}),
                "this lab has no instrument by that name: install it from the registry (admit: true runs its known answers in the sandbox), or look for another with invntr_registry_search")),
            Reason::BrokenInstrument => f("execution_error", "broken_instrument", step("invntr_instruments", json!({}), "the instrument's folder cannot be read; invntr_instruments lists the error under \"broken\"")),
            Reason::UnknownRun => f("invalid_input", "unknown_run", step("invntr_journal", json!({}), "the journal has no run by that id; invntr_journal lists the runs")),
            Reason::MissingArgument => {
                let mut s = step(tool, args.clone(), "call the same tool again with the argument named in \"needs\"; tools/list has the tool's inputSchema");
                s["needs"] = json!([r.subject]);
                f("invalid_input", "missing_argument", s)
            }
            Reason::StrayArguments => f("invalid_input", "stray_arguments", stray_step(args, inst, &list_one)),
            Reason::ReviewScope => f("not_allowed", "review_scope", step("invntr_instruments", json!({}),
                "outside what this review may use: tools/list has the tools you have, invntr_instruments the instruments")),
            Reason::CompiledPython | Reason::SymbolicLink | Reason::NotRegularFile | Reason::UnreadableFolder | Reason::PythonOutsideFolder | Reason::UnfingerprintedFile => {
                unclosed_failure(r.reason.unclosed_code().unwrap_or("compiled_python"), &r.subject)
            }
            Reason::OutsideAllowlist => f("not_allowed", "outside_allowlist", step("invntr_instruments", json!({}),
                "this session may run only the instruments on its allowlist: invntr_instruments marks each one \"callable\" (true or false). The person or program that started the session sets the list; use a callable instrument, or say that the task needs another")),
        };
    }
    if let Some(e) = err {
        let msg = format!("{e:#}");
        if msg.contains(crate::run::UNITS_HINT) {
            return f("invalid_input", "unit_mismatch", list_one("a unit did not match; the error says what to write instead"));
        }
        if msg.starts_with("pass \"") {
            // Argument checks not yet typed (publish, sweep and calibration specs).
            let mut s = step(tool, args.clone(), "call the same tool again with the argument the error names; tools/list has the tool's inputSchema");
            if let Some(k) = msg.strip_prefix("pass \"").and_then(|r| r.split('"').next()) {
                s["needs"] = json!([k]);
            }
            return f("invalid_input", "missing_argument", s);
        }
        return f("execution_error", "other", list_one("the call failed; the error says why. invntr_instruments shows the lab's instruments and their state"));
    }
    match body["refusal"].as_str() {
        Some("review_budget") => return f("not_allowed", "review_budget", step(review::BUDGET_TOOL, json!({}), "past the review's budget; invntr_budget says what is left")),
        Some("review_scope") => return f("not_allowed", "review_scope", step("invntr_instruments", json!({}), "outside what this review may use; invntr_instruments lists the instruments it may use")),
        Some(code @ ("compiled_python" | "symbolic_link" | "not_a_regular_file" | "unreadable_folder" | "python_outside_folder" | "unfingerprinted_file")) => {
            return unclosed_failure(code, inst.or(body["of"].as_str()).unwrap_or(""))
        }
        _ => {}
    }
    let run_id = body["run"].as_str().or(body["replay"].as_str());
    match body["status"].as_str() {
        Some("refused") => {
            let name = inst.unwrap_or("");
            // Revoked when the lab admitted it once (other files, or files it cannot fingerprint
            // now), not admitted when it never did. An unreadable register reads as never.
            let now = match instrument::find(&lab.instruments, name) {
                Ok(i) => lab.admission(&i),
                Err(e) => lab.register().map(|r| r.judge(name, Err(format!("{e:#}")))),
            };
            let had = now.is_ok_and(|a| a != Admission::NotAdmitted);
            let reason = if had { "revoked" } else { "not_admitted" };
            if review {
                return f("not_allowed", reason, list_one("the instrument is not admitted for its current files, and a reviewer cannot admit it; say so in the report"));
            }
            let mut s = step("invntr_selftest", json!({"instrument": name}),
                if had { "the instrument's files changed since it passed its selftest: run the selftest again, then make the call again" }
                else { "the instrument has not passed its selftest: run it, then make the call again" });
            s["then"] = json!({"tool": tool, "arguments": args});
            f("not_allowed", reason, s)
        }
        Some("invalid") => {
            if body["hint"].as_str() == Some(crate::run::UNITS_HINT) {
                return f("invalid_input", "unit_mismatch", list_one("a unit did not match; the error says what to write instead"));
            }
            f("invalid_input", "invalid_inputs", meta_shape_step(lab, review, tool, args, inst).unwrap_or_else(|| list_one("fix the inputs the error names; invntr_instruments with this instrument shows its inputs, units and version")))
        }
        // The files changed while the program ran (issue #38): nothing is wrong with the call or
        // the inputs, and nothing of the run was kept; the same call again is the next step.
        Some("failed") if body["error_source"] == crate::run::FILES_CHANGED => f("execution_error", "files_changed", step(tool, args.clone(),
            "the instrument's files changed while it ran, so its readings were not kept: make the same call again once they stop changing; if the new files have not passed their selftest, that call is refused and says so")),
        Some("failed") => match run_id {
            Some(id) => f("execution_error", "run_failed", step("invntr_show", json!({"run": id}), "the instrument ran and failed; its record has the error and the end of its stderr")),
            None => f("execution_error", "run_failed", list_one("the call ran and failed; the error says why")),
        },
        _ if body["files_changed"] == true || body["admission"]["files_changed"] == true => f("execution_error", "files_changed", step("invntr_selftest", json!({"instrument": inst.unwrap_or("")}),
            "the instrument's files changed during its selftest, so it was not admitted: run the selftest again once they stop changing")),
        _ if body["admitted"] == false => f("execution_error", "selftest_failed", list_one("the instrument failed its known answers and stays refused; the cases say which")),
        _ => f("execution_error", "other", list_one("the call did not succeed; the result says why")),
    }
}

/// The instrument's folder is not closed (issue #42): compiled Python where Python would load it,
/// a symbolic link, or another file its fingerprint leaves out. Nothing ran, and no tool can fix
/// it: a person deletes or replaces the files. So the next step is not the same call (an agent
/// following next steps would loop) but the catalogue entry, which shows the instrument as refused
/// and why until the files are gone.
fn unclosed_failure(code: &str, inst: &str) -> Failure {
    let reason = match code {
        "symbolic_link" => "symbolic_link",
        "not_a_regular_file" => "not_a_regular_file",
        "unreadable_folder" => "unreadable_folder",
        "python_outside_folder" => "python_outside_folder",
        "unfingerprinted_file" => "unfingerprinted_file",
        _ => "compiled_python",
    };
    Failure {
        class: "not_allowed",
        reason,
        step: step("invntr_instruments", json!({"instrument": inst}),
            "nothing ran: the instrument's folder holds files its fingerprint cannot vouch for (the error names them). No tool can remove them; a person with access to the lab's instruments folder must delete or replace them. Until then invntr_instruments shows this instrument as refused and why; tell the person, or use another instrument"),
    }
}

/// `invntr_run` given keys beside `instrument` and `inputs`: when the keys are only inputs put in the
/// wrong place (no "inputs" given, no "version"), the next step is the same call with them moved
/// inside "inputs". Otherwise, the instrument's schema.
fn stray_step(args: &Value, inst: Option<&str>, list_one: &dyn Fn(&str) -> Value) -> Value {
    let stray: serde_json::Map<String, Value> = args.as_object().into_iter().flatten().filter(|(k, _)| *k != "instrument" && *k != "inputs").map(|(k, v)| (k.clone(), v.clone())).collect();
    match inst {
        Some(i) if args.get("inputs").is_none() && !stray.contains_key("version") => step(
            "invntr_run",
            json!({"instrument": i, "inputs": stray}),
            "the same call with the inputs moved inside \"inputs\"; nothing ran",
        ),
        _ => list_one("put the inputs inside \"inputs\"; invntr_instruments with this instrument shows its inputs and the version this lab has"),
    }
}

/// `run_<name>` called with the meta-tool's shape (`{"inputs": {...}}`) for an instrument that has no
/// input called "inputs": the next step is the same inputs through `invntr_run`.
fn meta_shape_step(lab: &Lab, review: bool, tool: &str, args: &Value, inst: Option<&str>) -> Option<Value> {
    let name = tool.strip_prefix("run_")?;
    let keys: Vec<&String> = args.as_object()?.keys().collect();
    if review || keys != ["inputs"] || !args["inputs"].is_object() {
        return None;
    }
    let i = instrument::find(&lab.instruments, inst.unwrap_or(name)).ok()?;
    if !i.manifest["inputs"]["properties"]["inputs"].is_null() {
        return None;
    }
    Some(step("invntr_run", json!({"instrument": name, "inputs": args["inputs"]}), "run_<name> takes the inputs themselves; this is the same call through invntr_run, which takes them inside \"inputs\""))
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
            let inst_name = need_str(args, "instrument")?;
            let inst = instrument::find(&lab.instruments, inst_name)?;
            stray_run_args(&inst, args)?;
            let inputs = args.get("inputs").cloned().unwrap_or_else(|| json!({}));
            let rec = run::execute(lab, &inst, &inputs, Plan::default())?;
            let images = images(lab, &rec);
            let err = rec["status"] != "ok";
            Ok((summary(&rec), images, err))
        }
        "invntr_registry_search" => {
            let q = need_str(args, "query")?;
            let reg = args["registry"].as_str().map(String::from);
            let raw = crate::registry::search(q, reg)?;
            // Short forms by default (the raw records carry every description and known-answer
            // case: 83 KB for seven results); the whole record of one instrument on request.
            let mut out = if args["full"] == true { crate::registry::full_record(&raw, q)? } else { crate::registry::compact_search(&raw) };
            if let Some(a) = &lab.allow {
                for r in out["results"].as_array_mut().into_iter().flatten() {
                    let callable = r["name"].as_str().is_some_and(|n| a.permits(n));
                    r["callable"] = json!(callable);
                    if !callable {
                        // No install call for a result this session would be refused for.
                        if let Some(o) = r.as_object_mut() {
                            o.remove("install");
                        }
                    }
                }
            }
            Ok((out, vec![], false))
        }
        "invntr_registry_install" => {
            let what = need_str(args, "name")?;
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
        "invntr_instruments" => Ok((only_instrument(crate::list(lab)?, args)?, vec![], false)),
        "invntr_selftest" => {
            let inst_name = need_str(args, "instrument")?;
            let _ = crate::shelf::materialize_if_missing(lab, inst_name)?;
            let i = instrument::find(&lab.instruments, inst_name)?;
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
        "invntr_show" => Ok((lab.find_run(need_str(args, "run")?)?, vec![], false)),
        "invntr_replay" => {
            let r = run::replay(lab, need_str(args, "run")?)?;
            let err = r["status"] != "ok";
            Ok((r, vec![], err))
        }
        "invntr_file" => {
            let rec = lab.find_run(need_str(args, "run")?)?;
            let file = need_str(args, "file")?;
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
            Ok((lab.add_to_study(need_str(args, "name")?, &runs, args["note"].as_str())?, vec![], false))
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
        "invntr_recipe_save" => Ok((crate::recipe::save(lab, need_str(args, "study")?, std::path::Path::new(need_str(args, "file")?))?, vec![], false)),
        "invntr_recipe_run" => {
            let opt = crate::recipe::Options { study: args["study"].as_str().map(String::from), admit: args["admit"] == true };
            let out = crate::recipe::run_file(lab, std::path::Path::new(need_str(args, "file")?), &opt)?;
            let bad = out["summary"]["differ"] != 0 || out["summary"]["failed"] != 0;
            Ok((out, vec![], bad))
        }
        "invntr_report" => {
            let folder = std::path::PathBuf::from(need_str(args, "folder")?);
            Ok((crate::report::write(lab, need_str(args, "study")?, &folder)?, vec![], false))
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
        "invntr_claims" => Ok((crate::claim::list(lab, need_str(args, "study")?)?, vec![], false)),
        "invntr_review" => {
            let (study, opt) = review::from_mcp(args)?;
            let r = review::run(lab, &study, &opt)?;
            let err = r["status"] != "ok";
            Ok((r, vec![], err))
        }
        _ => Err(Refusal::new(Reason::UnknownTool, name, format!("no tool called {name}; tools/list shows them"))),
    }
}

/// The instrument a call names, checked against the session's allowlist before dispatch
/// (`allow.rs`, docs/allowlist.md). Calls that start no instrument's program (the journal, studies,
/// claims, reports, a registry search, an attack report) pass. The paths below dispatch check the
/// list again themselves (`run::execute`, `run::admit`, sweeps, calibrations, recipes, replays for
/// a page, reviews), so a call that reaches an instrument another way meets it there.
fn allow_gate(lab: &Lab, tool: &str, args: &Value) -> Result<()> {
    let Some(a) = &lab.allow else { return Ok(()) };
    let named = |key: &str| args[key].as_str().map(|n| n.split('@').next().unwrap_or(n).to_string());
    // Another registry could serve other code under a listed name (its own key signs it), and an
    // install puts that code on the shelf every session shares. Under a list, the registry is the
    // lab's own.
    if matches!(tool, "invntr_registry_install" | "invntr_registry_verify") && !args["registry"].is_null() {
        return Err(Refusal::new(Reason::OutsideAllowlist, "", format!(
            "this session has an allowlist, so {tool} cannot take \"registry\": another registry could serve other code under a listed name; nothing ran. Leave \"registry\" out to use the lab's own registry"
        )));
    }
    // The tools that write where the caller says may not write into the instruments folder: that
    // folder is the shelf, and a new folder in it is a change to what every session sees.
    let writes_to = match tool {
        "invntr_report" => args["folder"].as_str(),
        "invntr_recipe_save" => args["file"].as_str(),
        "invntr_publish" => args["out"].as_str(),
        _ => None,
    };
    if let Some(p) = writes_to.filter(|p| crate::allow::inside(&lab.instruments, std::path::Path::new(p))) {
        return Err(Refusal::new(Reason::OutsideAllowlist, "", format!(
            "this session has an allowlist, so {tool} cannot write into the instruments folder ({p}): that folder is the shelf other sessions share; nothing was written. Choose a path outside it"
        )));
    }
    let (inst, action) = match tool {
        t if t.starts_with("run_") => (Some(t["run_".len()..].to_string()), "run"),
        "invntr_run" => (named("instrument"), "run"),
        "invntr_selftest" => (named("instrument"), "be admitted (its selftest builds and runs it)"),
        "invntr_sweep" => (named("instrument"), "be swept"),
        "invntr_calibrate" => (named("instrument"), "be calibrated"),
        // A sweep's record names its instrument under "of" (its "instrument" is the word "sweep").
        "invntr_replay" => (args["run"].as_str().and_then(|r| lab.find_run(r).ok()).and_then(|r| r[if r["kind"] == "sweep" { "of" } else { "instrument" }].as_str().map(String::from)), "be replayed"),
        "invntr_registry_install" => (named("name"), "be installed into this lab"),
        "invntr_registry_verify" => match named("name") {
            Some(n) => (Some(n), "be verified for the registry"),
            None => {
                return Err(Refusal::new(Reason::OutsideAllowlist, "", format!(
                    "this session has an allowlist, so invntr_registry_verify needs \"name\", one of: {}; without it the registry could hand over a job for any instrument; nothing ran",
                    a.names().join(", ")
                )))
            }
        },
        _ => (None, ""),
    };
    match inst {
        Some(n) if !a.permits(&n) => Err(a.refusal(&n, action)),
        _ => Ok(()),
    }
}

/// `invntr_instruments` with `instrument`: that instrument's entry only (and its folder, if broken).
/// A name the lab does not have is refused as an unknown instrument.
pub fn only_instrument(mut v: Value, args: &Value) -> Result<Value> {
    let Some(name) = args["instrument"].as_str() else { return Ok(v) };
    for (k, key) in [("instruments", "name"), ("broken", "folder")] {
        if let Some(a) = v[k].as_array_mut() {
            a.retain(|i| i[key] == name);
        }
    }
    if v["instruments"].as_array().is_none_or(|a| a.is_empty()) && v["broken"].as_array().is_none_or(|a| a.is_empty()) {
        return Err(Refusal::new(Reason::UnknownInstrument, name, format!("no instrument called {name}; invntr_instruments lists them")));
    }
    Ok(v)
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
    Err(Refusal::new(Reason::StrayArguments, inst.name.as_str(), msg))
}

/// The part of a record worth reading: no hashes except where they identify outputs.
pub fn summary(rec: &Value) -> Value {
    let mut s = json!({"id": rec["id"], "run": rec["id"], "kind": rec["kind"], "instrument": rec["instrument"], "status": rec["status"]});
    // "refusal": why a run was refused when it is not the gate's admission (compiled Python, issue #42).
    for k in ["study", "inputs", "values", "duration_s", "error", "errors", "hint", "stderr_tail", "parent", "refusal"] {
        if !rec[k].is_null() {
            s[k] = rec[k].clone();
        }
    }
    // A run whose files changed while it ran: what the gate let through and what was there at
    // the end, so the caller sees why it failed without opening the record.
    if rec["error_source"] == crate::run::FILES_CHANGED {
        for k in ["error_source", "instrument_hash", "instrument_hash_after"] {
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

    fn rpc(lab: &Lab, session: Option<&Session>, method: &str, params: Value) -> (String, Value) {
        let line = respond(lab, session, Some(20), &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        (line, v["result"].clone())
    }

    fn body(result: &Value) -> Value {
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn rows(lab: &Lab) -> Vec<Value> {
        let raw = std::fs::read_to_string(lab.root.join("mcp_telemetry.jsonl")).unwrap_or_default();
        raw.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// A small instrument, y = k x, that really runs (python3).
    fn lin(lab: &Lab, name: &str, k: i64) {
        let dir = lab.instruments.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = json!({"name": name, "version": "1", "command": ["python3", "{dir}/run.py"],
            "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}}},
            "selftest": [{"name": "k", "inputs": {"x": 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]});
        std::fs::write(dir.join("instrument.json"), manifest.to_string()).unwrap();
        std::fs::write(dir.join("run.py"), format!("import json\nr = json.load(open('request.json'))['inputs']\njson.dump({{'values': {{'y': {k} * r['x']}}}}, open('result.json', 'w'))\n")).unwrap();
    }

    /// `initialize` answers with a version this server speaks: the client's own when it is one of
    /// them, otherwise the newest. It used to echo whatever string the client sent.
    #[test]
    fn initialize_answers_with_a_protocol_version_it_speaks() {
        let lab = temp_lab("protocol");
        let asked = |v: Value| rpc(&lab, None, "initialize", json!({"protocolVersion": v, "capabilities": {}})).1["protocolVersion"].clone();
        for v in PROTOCOL_VERSIONS {
            assert_eq!(asked(json!(v)), v, "a version it speaks is answered with itself");
        }
        for v in [json!("1999-01-01"), json!("2025-11-25"), json!("2099-01-01"), json!(""), Value::Null, json!(7)] {
            assert_eq!(asked(v.clone()), "2025-06-18", "asked for {v}");
        }
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A tool's description says "Admitted." only when the lab holds an admission for these exact
    /// files. An instrument whose program is not built (its hash cannot be computed) and that was
    /// never admitted is not admitted.
    #[test]
    fn an_unbuilt_instrument_with_no_admission_is_not_described_as_admitted() {
        let lab = temp_lab("unbuilt");
        lin(&lab, "lin", 3);
        let dir = lab.instruments.join("unbuilt");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = json!({"name": "unbuilt", "version": "1", "command": ["{dir}/bin/prog"], "hash_files": ["bin/prog"],
            "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}}},
            "selftest": [{"name": "k", "inputs": {"x": 2}, "expect": {"y": {"value": 2, "rel_tol": 0}}}]});
        std::fs::write(dir.join("instrument.json"), manifest.to_string()).unwrap();
        let inst = instrument::find(&lab.instruments, "unbuilt").unwrap();
        assert!(inst.hash().is_err(), "the test needs an instrument whose hash cannot be computed");
        rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "lin"}}));
        let (_, list) = rpc(&lab, None, "tools/list", json!({}));
        let desc = |n: &str| list["tools"].as_array().unwrap().iter().find(|t| t["name"] == n).and_then(|t| t["description"].as_str()).unwrap_or("").to_string();
        assert!(desc("run_lin").contains(" Admitted."), "{}", desc("run_lin"));
        assert!(desc("run_unbuilt").contains("NOT admitted") && !desc("run_unbuilt").contains(" Admitted."), "{}", desc("run_unbuilt"));
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    #[test]
    fn telemetry_logs_tools_list_and_wrong_tool_errors() {
        let lab = temp_lab("telemetry");
        let (line, list) = rpc(&lab, None, "tools/list", json!({}));
        assert!(list["tools"].as_array().unwrap().len() >= 20);

        let (_, err1) = rpc(&lab, None, "tools/call", json!({"name": "nonexistent_mcp_tool", "arguments": {}}));
        assert_eq!(err1["isError"], true);

        let (_, err2) = rpc(&lab, None, "tools/call", json!({"name": "invntr_run", "arguments": {"instrument": "ghost_solver", "inputs": {}}}));
        assert_eq!(err2["isError"], true);

        let rows = rows(&lab);
        assert_eq!(rows.len(), 3);

        assert_eq!(rows[0]["event"], "tools_list");
        assert!(rows[0]["schema_bytes"].as_u64().unwrap() > 1000);
        assert!(rows[0]["est_tokens"].as_u64().unwrap() > 250);
        assert_eq!(rows[0]["collapsed"], false);
        // The size is the exact line the client reads, and the token figure says it is an estimate.
        assert_eq!(rows[0]["reply_bytes"].as_u64().unwrap() as usize, line.len());
        assert_eq!(rows[0]["est_tokens"].as_u64().unwrap() as usize, line.len().div_ceil(4));
        assert!(rows[0]["est_tokens_rule"].as_str().unwrap().starts_with("estimate"));

        assert_eq!(rows[1]["event"], "tool_error");
        assert_eq!(rows[1]["tool"], "nonexistent_mcp_tool");
        assert_eq!(rows[1]["category"], "unknown_tool");
        assert_eq!(rows[1]["error_class"], "unknown_target");

        assert_eq!(rows[2]["event"], "tool_error");
        assert_eq!(rows[2]["tool"], "invntr_run");
        assert_eq!(rows[2]["instrument"], "ghost_solver");
        assert_eq!(rows[2]["category"], "uninstalled_instrument");
        assert_eq!(rows[2]["reason"], "unknown_instrument");

        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// The catalogue version is in every result, stays the same while nothing about the
    /// instruments changes, and changes when one is added, admitted or edited.
    #[test]
    fn catalogue_version_follows_instruments_and_admissions_only() {
        let lab = temp_lab("catalogue");
        let v = |r: &Value| r["_meta"][CATALOGUE_KEY].as_str().unwrap().to_string();
        let (_, l0) = rpc(&lab, None, "tools/list", json!({}));
        let (_, j0) = rpc(&lab, None, "tools/call", json!({"name": "invntr_journal", "arguments": {}}));
        let (_, p0) = rpc(&lab, None, "ping", json!({}));
        assert!(j0["content"][0]["text"].as_str().unwrap().starts_with('['), "an array body keeps its shape");
        assert_eq!((v(&l0), v(&p0)), (v(&j0), v(&j0)), "unchanged across calls when nothing changed");

        lin(&lab, "lin", 3);
        let (_, added) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {}}));
        assert_ne!(v(&added), v(&j0), "changes when an instrument is added");

        let (_, admitted) = rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "lin"}}));
        assert_eq!(admitted["isError"], false, "{admitted}");
        assert_ne!(v(&admitted), v(&added), "changes when it is admitted (the result already has the new value)");

        let (_, ran) = rpc(&lab, None, "tools/call", json!({"name": "run_lin", "arguments": {"x": 2}}));
        assert_eq!(ran["isError"], false, "{ran}");
        let (_, again) = rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "lin"}}));
        assert_eq!(v(&ran), v(&admitted), "a run does not change it");
        assert_eq!(v(&again), v(&admitted), "admitting the same files again does not change it");

        std::fs::write(lab.instruments.join("lin").join("notes.txt"), "edited").unwrap();
        let (_, edited) = rpc(&lab, None, "tools/list", json!({}));
        assert_ne!(v(&edited), v(&admitted), "changes when an admitted instrument is edited (revoked)");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A refused call carries the next step as {tool, arguments}; a script follows it without
    /// reading prose, makes the original call again ("then"), and it succeeds.
    #[test]
    fn a_refusal_names_a_next_step_a_script_can_follow() {
        let lab = temp_lab("next-step");
        lin(&lab, "lin", 3);
        let call0 = json!({"name": "run_lin", "arguments": {"x": 2}});
        let (_, refused) = rpc(&lab, None, "tools/call", call0.clone());
        let b = body(&refused);
        assert_eq!((refused["isError"].as_bool(), b["status"].as_str()), (Some(true), Some("refused")));
        assert_eq!(b["next_step"], refused["_meta"][NEXT_STEP_KEY], "the same step in the text and in _meta");
        assert_eq!(refused["_meta"][ERROR_CLASS_KEY], "not_allowed");
        assert_eq!(b["catalogue_version"], refused["_meta"][CATALOGUE_KEY]);
        let step = &b["next_step"];
        let (_, done) = rpc(&lab, None, "tools/call", json!({"name": step["tool"], "arguments": step["arguments"]}));
        assert_eq!(done["isError"], false, "{done}");
        let then = &step["then"];
        assert_eq!(json!({"name": then["tool"], "arguments": then["arguments"]}), call0);
        let (_, ok) = rpc(&lab, None, "tools/call", json!({"name": then["tool"], "arguments": then["arguments"]}));
        assert_eq!((ok["isError"].as_bool(), body(&ok)["values"]["y"].as_f64()), (Some(false), Some(6.0)));

        // Inputs beside "instrument": the next step is the same call with them inside "inputs".
        let (_, flat) = rpc(&lab, None, "tools/call", json!({"name": "invntr_run", "arguments": {"instrument": "lin", "x": 5}}));
        let s = &body(&flat)["next_step"];
        assert_eq!(s["arguments"], json!({"instrument": "lin", "inputs": {"x": 5}}));
        let (_, ok) = rpc(&lab, None, "tools/call", json!({"name": s["tool"], "arguments": s["arguments"]}));
        assert_eq!(body(&ok)["values"]["y"].as_f64(), Some(15.0));

        // The meta-tool's shape sent to run_<name>: the next step is the same inputs through invntr_run.
        let (_, shaped) = rpc(&lab, None, "tools/call", json!({"name": "run_lin", "arguments": {"inputs": {"x": 4}}}));
        let s = &body(&shaped)["next_step"];
        assert_eq!((s["tool"].as_str(), &s["arguments"]), (Some("invntr_run"), &json!({"instrument": "lin", "inputs": {"x": 4}})));

        // A missing argument names what is needed; an unknown run points at the journal.
        let (_, miss) = rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {}}));
        assert_eq!(body(&miss)["next_step"]["needs"], json!(["instrument"]));
        let (_, norun) = rpc(&lab, None, "tools/call", json!({"name": "invntr_show", "arguments": {"run": "r9999"}}));
        assert_eq!(body(&norun)["next_step"]["tool"], "invntr_journal");

        // One instrument's schema on its own: a smaller reply than the whole list.
        lin(&lab, "lin2", 2);
        let (one_line, one) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {"instrument": "lin"}}));
        let (all_line, _) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {}}));
        assert_eq!(body(&one)["instruments"].as_array().unwrap().len(), 1);
        assert!(one_line.len() < all_line.len());

        let rows = rows(&lab);
        let classes: Vec<&str> = rows.iter().filter_map(|r| r["error_class"].as_str()).collect();
        assert_eq!(classes, ["not_allowed", "invalid_input", "invalid_input", "invalid_input", "invalid_input"]);
        assert!(rows.iter().filter(|r| r["event"] == "tool_call" || r["event"] == "tool_error").all(|r| r["reply_bytes"].as_u64().unwrap() > 0));
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// In a blind review, every next step names a tool the reviewer is allowed to call.
    #[test]
    fn review_refusals_point_only_at_tools_the_reviewer_has() {
        let lab = temp_lab("review-steps");
        lin(&lab, "lin", 3);
        lin(&lab, "other", 2);
        let s = Session { review: "rv".into(), study: "st".into(), review_study: "Review of st".into(), max_runs: 1, max_minutes: 5.0, instruments: vec!["lin".into()] };
        let calls = [
            json!({"name": "run_lin", "arguments": {"x": 1}}),
            json!({"name": "run_other", "arguments": {"x": 1}}),
            json!({"name": "invntr_selftest", "arguments": {"instrument": "lin"}}),
            json!({"name": "invntr_run", "arguments": {"instrument": "lin", "inputs": {}}}),
            json!({"name": "invntr_show", "arguments": {}}),
            json!({"name": "invntr_instruments", "arguments": {"instrument": "ghost"}}),
            json!({"name": "no_such_tool", "arguments": {}}),
        ];
        for c in calls {
            let (_, r) = rpc(&lab, Some(&s), "tools/call", c.clone());
            assert_eq!(r["isError"], true, "{c} -> {r}");
            let t = r["_meta"][NEXT_STEP_KEY]["tool"].as_str().unwrap().to_string();
            assert!(review::allowed(&s, &t), "{c}: next step {t} is not a reviewer's tool");
        }
        // Past the review's budget: the next step is invntr_budget.
        rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "lin"}}));
        let (_, first) = rpc(&lab, Some(&s), "tools/call", json!({"name": "run_lin", "arguments": {"x": 1}}));
        assert_eq!(first["isError"], false, "{first}");
        let (_, over) = rpc(&lab, Some(&s), "tools/call", json!({"name": "run_lin", "arguments": {"x": 2}}));
        assert_eq!(over["_meta"][ERROR_CLASS_KEY], "not_allowed", "{over}");
        assert_eq!(over["_meta"][NEXT_STEP_KEY]["tool"], review::BUDGET_TOOL);
        let (_, left) = rpc(&lab, Some(&s), "tools/call", json!({"name": review::BUDGET_TOOL, "arguments": {}}));
        assert_eq!(left["isError"], false);
        assert_eq!(rows(&lab).last().unwrap()["event"], "tool_call");
        assert_eq!(rows(&lab).iter().rev().nth(1).unwrap()["reason"], "review_budget");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// With an allowlist, every way of making an instrument off the list do something is refused
    /// before anything is journalled, counted as its own reason, with a next step the session may
    /// take; the catalogue still shows every instrument, marked callable or not; the list's own
    /// instruments run as before.
    #[test]
    fn an_allowlist_refuses_every_way_of_running_an_instrument_off_it() {
        let mut lab = temp_lab("allow");
        lin(&lab, "lin", 3);
        lin(&lab, "other", 2);
        for i in ["lin", "other"] {
            rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": i}}));
        }
        // What the person did before the session: a run of `other`, in a study with a claim, saved as a recipe.
        let (_, r) = rpc(&lab, None, "tools/call", json!({"name": "run_other", "arguments": {"x": 1}}));
        let other_run = body(&r)["run"].as_str().unwrap().to_string();
        rpc(&lab, None, "tools/call", json!({"name": "invntr_study", "arguments": {"name": "s", "runs": [other_run]}}));
        let (_, c) = rpc(&lab, None, "tools/call", json!({"name": "invntr_claim", "arguments": {"study": "s", "run": other_run, "reading": "y", "at_least": 0, "text": "y is not negative"}}));
        assert_eq!(c["isError"], false, "{c}");
        let recipe = lab.root.parent().unwrap().join("s.recipe.json");
        let (_, rs) = rpc(&lab, None, "tools/call", json!({"name": "invntr_recipe_save", "arguments": {"study": "s", "file": recipe}}));
        assert_eq!(rs["isError"], false, "{rs}");
        let open_version = catalogue_version(&lab);
        let (_, open_list) = rpc(&lab, None, "tools/list", json!({}));
        assert!(open_list["_meta"].get(ALLOWLIST_KEY).is_none(), "no allowlist field without a list");
        let (_, open_cat) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {}}));
        assert!(body(&open_cat)["instruments"][0].get("callable").is_none() && body(&open_cat).get("allowlist").is_none());

        lab.allow = Some(crate::allow::Allowlist::of(&["lin".to_string()], "--allow"));
        assert_ne!(catalogue_version(&lab), open_version, "a list changes what the catalogue says");
        let (_, list) = rpc(&lab, None, "tools/list", json!({}));
        let names: Vec<&str> = list["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"run_lin") && !names.contains(&"run_other") && names.contains(&"invntr_run"), "{names:?}");
        assert_eq!(list["_meta"][ALLOWLIST_KEY], json!(["lin"]));
        let (_, cat) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {}}));
        let callable: Vec<(String, bool)> = body(&cat)["instruments"].as_array().unwrap().iter().map(|i| (i["name"].as_str().unwrap().to_string(), i["callable"].as_bool().unwrap())).collect();
        assert_eq!(callable, [("lin".to_string(), true), ("other".to_string(), false)], "the catalogue shows both");

        let journal = lab.journal().unwrap().len();
        let page = lab.root.parent().unwrap().join("s.html");
        let calls = [
            json!({"name": "run_other", "arguments": {"x": 1}}),
            json!({"name": "invntr_run", "arguments": {"instrument": "other", "inputs": {"x": 1}}}),
            json!({"name": "invntr_selftest", "arguments": {"instrument": "other"}}),
            json!({"name": "invntr_sweep", "arguments": {"instrument": "other", "grid": {"x": [1, 2]}}}),
            json!({"name": "invntr_calibrate", "arguments": {"instrument": "other", "parameters": {"x": {"min": 0, "max": 2}}, "compare": [{"name": "c", "model": {"reading": "y"}, "measured": {"value": 1}}]}}),
            json!({"name": "invntr_replay", "arguments": {"run": other_run}}),
            json!({"name": "invntr_registry_install", "arguments": {"name": "other@1", "admit": false}}),
            json!({"name": "invntr_registry_verify", "arguments": {}}),
            json!({"name": "invntr_registry_verify", "arguments": {"name": "other"}}),
            json!({"name": "invntr_recipe_run", "arguments": {"file": recipe, "admit": true}}),
            json!({"name": "invntr_publish", "arguments": {"study": "s", "out": page, "replay": true}}),
            json!({"name": "invntr_review", "arguments": {"study": "s", "instruments": ["other"]}}),
            json!({"name": "invntr_review", "arguments": {"study": "s", "reviewer": "true"}}),
            json!({"name": "invntr_review", "arguments": {"study": "s"}}),
            json!({"name": "invntr_run", "arguments": {"instrument": "never_installed", "inputs": {}}}),
        ];
        for c in &calls {
            let (_, r) = rpc(&lab, None, "tools/call", c.clone());
            assert_eq!((r["isError"].as_bool(), r["_meta"][ERROR_CLASS_KEY].as_str()), (Some(true), Some("not_allowed")), "{c} -> {r}");
            let row = rows(&lab).pop().unwrap();
            assert_eq!((row["reason"].as_str(), row["category"].as_str()), (Some("outside_allowlist"), Some("outside_allowlist")), "{c} -> {row}");
            let step = &r["_meta"][NEXT_STEP_KEY];
            let (_, done) = rpc(&lab, None, "tools/call", json!({"name": step["tool"], "arguments": step["arguments"]}));
            assert_eq!(done["isError"], false, "{c}: its next step must be one this session may take: {done}");
        }
        assert_eq!(lab.journal().unwrap().len(), journal, "nothing was journalled: no program ran");
        assert!(!page.exists(), "the page was not written");
        // Asking the catalogue about a name the lab lacks and the list does not hold: the next step
        // is the catalogue, never an install the list would refuse.
        let (_, r) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {"instrument": "never_installed"}}));
        assert_eq!((r["_meta"][ERROR_CLASS_KEY].as_str(), r["_meta"][NEXT_STEP_KEY]["tool"].as_str()), (Some("unknown_target"), Some("invntr_instruments")), "{r}");

        // Below dispatch, the same list: a direct run, sweep or replay of `other` is refused there too.
        let other = instrument::find(&lab.instruments, "other").unwrap();
        for e in [
            run::execute(&lab, &other, &json!({"x": 1}), Plan::default()).unwrap_err(),
            run::admit(&lab, &other).unwrap_err(),
            crate::sweep::sweep(&lab, &json!({"instrument": "other", "grid": {"x": [1]}}), false).unwrap_err(),
            run::replay(&lab, &other_run).unwrap_err(),
        ] {
            assert_eq!(Refusal::of(&e).map(|r| r.reason), Some(Reason::OutsideAllowlist), "{e:#}");
        }
        assert_eq!(lab.journal().unwrap().len(), journal);

        // The list's own instrument runs; publishing without replays runs nothing and is allowed.
        let (_, ok) = rpc(&lab, None, "tools/call", json!({"name": "run_lin", "arguments": {"x": 2}}));
        assert_eq!((ok["isError"].as_bool(), body(&ok)["values"]["y"].as_f64()), (Some(false), Some(6.0)));
        let (_, pubd) = rpc(&lab, None, "tools/call", json!({"name": "invntr_publish", "arguments": {"study": "s", "out": page}}));
        assert_eq!(pubd["isError"], false, "{pubd}");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// What an independent review of the allowlist found (11 December 2026). Each is refused now,
    /// before anything runs or is written: another registry for a listed name, a write into the
    /// instruments folder, a recipe step that carries two instrument names, and the replay of a
    /// sweep of an instrument off the list.
    #[test]
    fn an_allowlist_is_not_widened_by_another_registry_a_shelf_write_or_a_two_name_recipe_step() {
        let mut lab = temp_lab("allow-review");
        lin(&lab, "lin", 3);
        lin(&lab, "other", 2);
        for i in ["lin", "other"] {
            rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": i}}));
        }
        let (_, r) = rpc(&lab, None, "tools/call", json!({"name": "run_lin", "arguments": {"x": 1}}));
        let lin_run = body(&r)["run"].as_str().unwrap().to_string();
        rpc(&lab, None, "tools/call", json!({"name": "invntr_study", "arguments": {"name": "s", "runs": [lin_run]}}));
        let (_, sw) = rpc(&lab, None, "tools/call", json!({"name": "invntr_sweep", "arguments": {"instrument": "other", "grid": {"x": [1, 2]}}}));
        let sweep_run = body(&sw)["run"].as_str().unwrap().to_string();
        let base = lab.root.parent().unwrap().to_path_buf();
        let recipe = base.join("two-names.recipe.json");
        let steps = json!([{"id": "s1", "instrument": "lin", "inputs": {"x": 1}}, {"id": "s2", "instrument": "lin", "sweep": {"instrument": "other", "grid": {"x": [1, 2]}}}]);
        std::fs::write(&recipe, json!({"format": crate::recipe::FORMAT, "name": "two names", "steps": steps}).to_string()).unwrap();

        lab.allow = Some(crate::allow::Allowlist::of(&["lin".to_string()], "--allow"));
        let journal = lab.journal().unwrap().len();
        let shelf = || std::fs::read_dir(&lab.instruments).unwrap().count();
        let shelf_before = shelf();
        let elsewhere = "http://127.0.0.1:9";
        let calls = [
            json!({"name": "invntr_registry_install", "arguments": {"name": "lin", "replace": true, "registry": elsewhere}}),
            json!({"name": "invntr_registry_verify", "arguments": {"name": "lin", "registry": elsewhere}}),
            json!({"name": "invntr_report", "arguments": {"study": "s", "folder": lab.instruments}}),
            json!({"name": "invntr_report", "arguments": {"study": "s", "folder": lab.instruments.join("new")}}),
            json!({"name": "invntr_recipe_save", "arguments": {"study": "s", "file": lab.instruments.join("zz").join("instrument.json")}}),
            json!({"name": "invntr_publish", "arguments": {"study": "s", "out": lab.instruments.join("p.html")}}),
            json!({"name": "invntr_recipe_run", "arguments": {"file": recipe}}),
            json!({"name": "invntr_replay", "arguments": {"run": sweep_run}}),
        ];
        for c in &calls {
            let (_, r) = rpc(&lab, None, "tools/call", c.clone());
            assert_eq!((r["isError"].as_bool(), r["_meta"][ERROR_CLASS_KEY].as_str()), (Some(true), Some("not_allowed")), "{c} -> {r}");
            let row = rows(&lab).pop().unwrap();
            assert_eq!(row["reason"].as_str(), Some("outside_allowlist"), "{c} -> {row}");
        }
        let (_, r) = rpc(&lab, None, "tools/call", calls[7].clone());
        assert!(r["content"][0]["text"].as_str().unwrap().contains("other is not on this session's allowlist"), "the refusal names the swept instrument, not the word sweep: {r}");
        assert_eq!(lab.journal().unwrap().len(), journal, "nothing was journalled: the recipe did not run its first step");
        assert_eq!(shelf(), shelf_before, "nothing was written into the instruments folder");

        // Outside the shelf the same tools work, and the lab's own registry is not refused by the list.
        let (_, rep) = rpc(&lab, None, "tools/call", json!({"name": "invntr_report", "arguments": {"study": "s", "folder": base.join("report")}}));
        assert_eq!(rep["isError"], false, "{rep}");
        let (_, saved) = rpc(&lab, None, "tools/call", json!({"name": "invntr_recipe_save", "arguments": {"study": "s", "file": base.join("s.recipe.json")}}));
        assert_eq!(saved["isError"], false, "{saved}");
        let _ = std::fs::remove_dir_all(&base);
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

        let flat = call(&lab, &json!({"name": "invntr_run", "arguments": {"instrument": "lin", "x": 5}}), None, "").0;
        assert_eq!(flat["isError"], true);
        let body: Value = serde_json::from_str(flat["content"][0]["text"].as_str().unwrap()).unwrap();
        let e = body["error"].as_str().unwrap();
        assert!(e.contains("\"x\"") && e.contains("inside \"inputs\"") && e.contains("nothing ran"), "{e}");
        assert_eq!(body["next_tool"], "invntr_instruments");

        let ver = call(&lab, &json!({"name": "invntr_run", "arguments": {"instrument": "lin", "version": "1", "inputs": {"x": 5}}}), None, "").0;
        let body: Value = serde_json::from_str(ver["content"][0]["text"].as_str().unwrap()).unwrap();
        let e = body["error"].as_str().unwrap();
        assert!(ver["isError"] == true && e.contains("lin version 2") && e.contains("invntr_registry_install"), "{e}");

        assert!(lab.journal().unwrap().is_empty(), "a refused call must not reach the run");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #38 over MCP: a run whose files changed while it ran is an execution error of its own
    /// reason, `files_changed`, not "the instrument ran and failed"; the reply says which files the
    /// gate saw and which were there at the end, and the next step is the same call again.
    #[test]
    fn a_run_whose_files_changed_names_the_change_and_the_same_call_as_its_next_step() {
        use crate::run::hold;
        let lab = temp_lab("files-changed");
        hold::put(&lab, "vm", "1.0.0", 3, "MARK-M1", false);
        rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "vm"}}));
        let args = json!({"x": 2, "i": 1});
        let reply = std::thread::scope(|s| {
            let call = s.spawn(|| rpc(&lab, None, "tools/call", json!({"name": "run_vm", "arguments": args})).1);
            let folder = hold::held(&lab);
            hold::put(&lab, "vm", "1.0.1", 7, "MARK-M2", false);
            hold::release(&folder);
            call.join().unwrap()
        });
        assert_eq!(reply["isError"], true, "{reply:#}");
        let b = body(&reply);
        assert_eq!(b["status"], "failed");
        assert_eq!(b["error_source"], crate::run::FILES_CHANGED);
        assert!(b["instrument_hash"].is_string() && b["instrument_hash_after"].is_string() && b["instrument_hash"] != b["instrument_hash_after"], "{b:#}");
        assert!(b.get("values").is_none() && b.get("files").is_none(), "{b:#}");
        assert_eq!(b["next_step"]["tool"], "run_vm");
        assert_eq!(b["next_step"]["arguments"], args);
        assert_eq!(reply["_meta"][ERROR_CLASS_KEY], "execution_error");
        let row = rows(&lab).into_iter().last().unwrap();
        assert_eq!((row["error_class"].as_str(), row["reason"].as_str()), (Some("execution_error"), Some("files_changed")), "{row:#}");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A selftest over MCP whose files change while a case runs: not admitted, reason
    /// `files_changed`, and the next step is the selftest again.
    #[test]
    fn a_selftest_whose_files_changed_names_the_selftest_again_as_its_next_step() {
        use crate::run::hold;
        let lab = temp_lab("selftest-changed");
        hold::put(&lab, "vt", "1.0.0", 3, "MARK-T1", true);
        let reply = std::thread::scope(|s| {
            let call = s.spawn(|| rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "vt"}})).1);
            let folder = hold::held(&lab);
            hold::put(&lab, "vt", "1.0.1", 3, "MARK-T2", true);
            hold::release(&folder);
            call.join().unwrap()
        });
        assert_eq!(reply["isError"], true, "{reply:#}");
        let b = body(&reply);
        assert_eq!((b["admitted"].as_bool(), b["files_changed"].as_bool()), (Some(false), Some(true)), "{b:#}");
        assert_eq!(b["next_step"]["tool"], "invntr_selftest");
        assert_eq!(b["next_step"]["arguments"], json!({"instrument": "vt"}));
        let row = rows(&lab).into_iter().last().unwrap();
        assert_eq!((row["error_class"].as_str(), row["reason"].as_str()), (Some("execution_error"), Some("files_changed")), "{row:#}");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42 over MCP: compiled Python where Python would load it is its own refusal,
    /// `not_allowed` / `compiled_python`, with the catalogue as the next step (an agent that follows
    /// next steps must not loop on the same call) and the text that says a person must delete the
    /// files; for a run (a refused record) and for a selftest (no record).
    /// The catalogue and `invntr_instruments` say so too, not "unbuilt".
    #[test]
    fn compiled_python_is_its_own_refusal_over_mcp() {
        let lab = temp_lab("compiled-python");
        lin(&lab, "lp", 3);
        rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "lp"}}));
        std::fs::create_dir_all(lab.instruments.join("lp/__pycache__")).unwrap();
        std::fs::write(lab.instruments.join("lp/__pycache__/helper.cpython-313.pyc"), "bytecode").unwrap();
        let args = json!({"x": 2});
        let sweep = json!({"instrument": "lp", "base": {"x": 2}, "grid": {"x": [1, 2]}, "collect": ["y"]});
        let calibration = json!({"instrument": "lp", "base": {"x": 2}, "parameters": {"x": {"min": 1, "max": 3}},
            "compare": [{"name": "y", "model": {"reading": "y"}, "measured": {"value": 6}, "metric": "rms_rel"}], "max_runs": 5});
        for (tool, arguments) in [("run_lp", args.clone()), ("invntr_run", json!({"instrument": "lp", "inputs": args})), ("invntr_selftest", json!({"instrument": "lp"})),
            ("invntr_sweep", sweep), ("invntr_calibrate", calibration)] {
            let (_, reply) = rpc(&lab, None, "tools/call", json!({"name": tool, "arguments": arguments}));
            assert_eq!(reply["isError"], true, "{tool}: {reply:#}");
            assert_eq!(reply["_meta"][ERROR_CLASS_KEY], "not_allowed", "{tool}: {reply:#}");
            let text = reply["content"][0]["text"].as_str().unwrap();
            assert!(text.contains("__pycache__/helper.cpython-313.pyc") && text.contains("Delete them"), "{tool}: {text}");
            let b: Value = serde_json::from_str(text).unwrap();
            assert_eq!((b["next_step"]["tool"].as_str(), &b["next_step"]["arguments"]), (Some("invntr_instruments"), &json!({"instrument": "lp"})), "{tool}: the catalogue, not the same call (no loop): {text}");
            assert!(b["next_step"]["why"].as_str().unwrap().contains("a person"), "{text}");
            let row = rows(&lab).into_iter().last().unwrap();
            assert_eq!((row["error_class"].as_str(), row["reason"].as_str()), (Some("not_allowed"), Some("compiled_python")), "{tool}: {row:#}");
        }
        // The other reasons reach MCP the same way (each code is spelled in several places).
        lin(&lab, "lf", 3);
        rpc(&lab, None, "tools/call", json!({"name": "invntr_selftest", "arguments": {"instrument": "lf"}}));
        std::fs::remove_file(lab.instruments.join("lf/run.py")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(lab.instruments.join("lf/run.py")).status().unwrap().success());
        lin(&lab, "lo", 3);
        let mut m: Value = serde_json::from_str(&std::fs::read_to_string(lab.instruments.join("lo/instrument.json")).unwrap()).unwrap();
        m["hash_files"] = json!(["{dir}/../lf/instrument.json", "{dir}/../_shared.py"]);
        std::fs::write(lab.instruments.join("_shared.py"), "K = 3\n").unwrap();
        std::fs::write(lab.instruments.join("lo/instrument.json"), m.to_string()).unwrap();
        for (name, code, label) in [("lf", "not_a_regular_file", "refused: not a regular file"), ("lo", "python_outside_folder", "refused: Python named outside its folder")] {
            for (tool, arguments) in [("invntr_run", json!({"instrument": name, "inputs": {"x": 2}})), ("invntr_sweep", json!({"instrument": name, "base": {"x": 2}, "grid": {"x": [1, 2]}, "collect": ["y"]}))] {
                let (_, reply) = rpc(&lab, None, "tools/call", json!({"name": tool, "arguments": arguments}));
                assert_eq!(reply["_meta"][ERROR_CLASS_KEY], "not_allowed", "{name} {tool}: {reply:#}");
                let row = rows(&lab).into_iter().last().unwrap();
                assert_eq!(row["reason"].as_str(), Some(code), "{name} {tool}: {row:#}");
            }
            let (_, cat) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {"instrument": name}}));
            assert!(cat["content"][0]["text"].as_str().unwrap().contains(label), "{name}: {cat:#}");
        }
        std::fs::remove_file(lab.instruments.join("lf/run.py")).unwrap();
        let (_, list) = rpc(&lab, None, "tools/list", json!({}));
        let desc = list["tools"].as_array().unwrap().iter().find(|t| t["name"] == "run_lp").and_then(|t| t["description"].as_str()).unwrap_or("").to_string();
        assert!(desc.contains("REFUSED: its folder holds files") && !desc.contains("Admitted."), "{desc}");
        let (_, cat) = rpc(&lab, None, "tools/call", json!({"name": "invntr_instruments", "arguments": {"instrument": "lp"}}));
        let text = cat["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("refused: compiled Python") && !text.contains("unbuilt"), "{text}");
        let _ = std::fs::remove_dir_all(lab.root.parent().unwrap());
    }
}
