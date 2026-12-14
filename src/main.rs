//! invntr: the lab an AI invents in. See README.md.
//!
//!   invntr init [--dir=PATH] [--client=all|claude-code|codex|openclaw|antigravity]
//!                                       scaffold ./lab and empty ./instruments + print MCP config
//!   invntr list                         instruments, admission, schemas
//!   invntr typeset                      JSON string per line in, typeset forms out (for the site)
//!   invntr build <name>                 build a package from its Rust source, in the sandbox
//!   invntr build-record <cargo folder> [--instruments=DIR] [--by=TEXT]
//!                                       write build records for the programs that folder's cargo build made (packs/install.sh)
//!   invntr admit <name>|--all           run selftests (building first if needed); admit or revoke
//!   invntr run <name> [k=v ...] [--study=NAME]   run an instrument (values parsed as JSON, else string)
//!   invntr study <name> <run>... [--note=...]    put runs in a study (a named question and its runs)
//!   invntr studies                      the studies
//!   invntr journal [n]                  latest runs
//!   invntr show <run>                   one run's record
//!   invntr replay <run>|--all           run again, compare outputs
//!   invntr file <run> <name> [out]      one file a run wrote (or "log"), to out or stdout
//!   invntr export <folder>              every output file as <folder>/<run>/<name>, and the journal
//!   invntr runlog [file]                the journal in the run-log format (version 1)  
//!   invntr sweep <name> [k=v ...] --grid=.. | --uniform=.. --normal=.. --count=N --seed=S
//!         [--collect=path] [--within=path=lo:hi] [--jobs=N] [--study=NAME]   many runs, one record
//!   invntr stale [run ...]              runs made by a changed instrument, or fed by a stale run
//!   invntr challenge <name>|--all [--seed=S] [--count=N]
//!                                      run seeded inputs drawn from the schema, as the registry tests volunteers
//!   invntr agree <other journal.jsonl> [name ...]
//!                                      do this lab's runs agree with another machine's runs of the same inputs?
//!   invntr calibrate SPEC.json [--jobs=N] [--max-runs=N] [--seed=S] [--study=NAME]
//!                                      fit an instrument's inputs to measurements; every trial a journalled run
//!   invntr recipe save <study> <file.json>   the study as a file another lab can run again
//!   invntr recipe run <file.json> [--study=NAME] [--admit]
//!                                      run a recipe here, every step a journalled run; which readings agree, which differ
//!   invntr report <study> <folder>      a Markdown report of a study, with its files beside it
//!   invntr publish <study> <out.html> [--narrative=FILE.md] [--hero=rNNNN] [--max-mb=15] [--replay[=all]]
//!                                      one self-contained page of a study: every number opens its receipt
//!   invntr claim <study> --run=rNNNN --reading=KEY (--at-least=X | --at-most=X | --within=lo:hi) [--unit=U] --text="..."
//!                                      a claim tied to one reading of one run, evaluated on the spot
//!   invntr claims <study>               a study's claims: value, bound, holds or fails, the latest review's verdict
//!   invntr review <study> [--model=opus] [--reviewer=CMD] [--max-runs=40] [--max-minutes=30] [--timeout-minutes=90]
//!         [--instruments=a,b|all] [--max-usd=X]   a blind second AI attacks the claims through MCP; its report checked
//!   invntr units name <name>... | parse <unit> [<unit>] | check [<instrument>|--all]
//!                                      the unit convention: what a name or unit means, what a manifest declares
//!   invntr upgrade stage <name> --from=<folder> [--with=<name>,...] [--accept-loosened]
//!                                      stage an admitted instrument's next version in a mirror; the admitted one keeps running
//!   invntr upgrade status [<name>] | upgrade withdraw <name>
//!                                      what is staged; withdraw a staged version (docs/upgrades.md)
//!   invntr view                         write lab/view.html
//!   invntr mcp [--review=SESSION] [--max-inline-tools=20] [--allow=a,b] [--allow-file=PATH]
//!                                       serve MCP on stdio (a review's session: only a blind reviewer's tools, its budget enforced;
//!                                       an allowlist: only those instruments may run, be admitted or installed)
//!
//! The lab folder is $INVNTR_LAB (default ./lab); instruments are in $INVNTR_INSTRUMENTS
//! (default ./instruments). Legacy $BENCH_LAB / $BENCH_INSTRUMENTS fallbacks still work.

mod registry;
mod allow;
mod build;
mod build_record;
mod package;
mod calibrate;
mod claim;
mod instrument;
mod lab;
mod mcp;
mod refusal;
mod present;
mod publish;
mod recipe;
mod report;
mod review;
mod run;
mod sandbox;
#[cfg(target_os = "linux")]
mod landlock_sandbox;
mod shelf;
mod stale;
mod sweep;
mod twin;
mod units;
mod upgrade;
mod view;

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// A setting from the environment: `INVNTR_<name>`, or the older `BENCH_<name>` when that is unset.
pub fn setting(name: &str) -> Option<String> {
    std::env::var(format!("INVNTR_{name}")).ok().or_else(|| std::env::var(format!("BENCH_{name}")).ok())
}


fn main() {
    if let Err(e) = real_main() {
        eprintln!("invntr: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("--version" | "-V" | "version")) {
        println!("invntr {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if matches!(args.first().map(String::as_str), None | Some("--help" | "-h" | "help")) {
        println!("usage: invntr init [--dir=PATH] | list | schema <name> | registry join|search|install|submit|verify ... | build <name> | build-record <cargo folder> [--instruments=DIR] [--by=TEXT] | admit <name>|--all [--summary] | run <name> [k=v ...] | sweep <name> ... | calibrate SPEC.json ... | stale [run ...] | report <study> <folder> | publish <study> <out.html> [--narrative=FILE.md] [--hero=rNNNN] [--max-mb=15] [--replay[=all]] | claim <study> ... | claims <study> | review <study> ... | import <files> [--note=..] | journal [n] | show <run> | replay <run>|--all | file <run> <name> [out] | export <folder> | runlog [file] | upgrade stage|status|withdraw ... | view | mcp [--max-inline-tools=N] [--allow=a,b] [--allow-file=PATH]\n  {}\n  {}\n  {}\n  {}", sweep::USAGE, calibrate::USAGE, claim::USAGE, review::USAGE);
        return Ok(());
    }
    // The registry needs no lab: answer it before one is opened (and created).
    if args.first().map(String::as_str) == Some("registry") {
        if matches!(args.get(1).map(String::as_str), None | Some("--help" | "-h" | "help")) {
            println!("usage: invntr registry join --name=NAME | whoami | search WORDS [--full] | install NAME[@VERSION] [--into=DIR] [--replace] | vote NAME helpful|thin [--reason=TEXT] | submit FOLDER [--base=V] [--description=TEXT] [--dry-run] | export FOLDER --out=DIR | verify [NAME] [--loop] [--max-jobs=N] [--keep] | review PR --verdict=V [--comment=T] | attack PR ... | attacks PR | repro PR ATTACK --confirmed=true|false | merge PR [--override] | close PR | rate NAME@VERSION --trust=1..5   (all take --registry=URL)");
            return Ok(());
        }
        println!("{}", serde_json::to_string_pretty(&registry::main(&args[1..])?).unwrap());
        return Ok(());
    }
    // Typesetting for other programs (the website build): one JSON string per input line, one
    // {"plain", "html", "sentences", "error"} per output line, until input ends. No lab needed.
    if args.first().map(String::as_str) == Some("typeset") {
        use std::io::{BufRead, Write};
        use invntr_registry_core::typeset;
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            let v: Value = serde_json::from_str(&line).context("each line must be one JSON string or number")?;
            let rec = match v {
                Value::Number(x) => {
                    let n = typeset::number(x.as_f64().unwrap_or(f64::NAN));
                    json!({"plain": n, "html": typeset::escape(&n), "sentences": [n], "error": null})
                }
                Value::Object(o) if o.get("unit").is_some_and(Value::is_string) => {
                    let u = typeset::unit(o["unit"].as_str().unwrap_or(""));
                    json!({"plain": u, "html": typeset::escape(&u), "sentences": [u], "error": null})
                }
                Value::String(text) => json!({"plain": typeset::plain(&text), "html": typeset::html(&text), "sentences": typeset::sentences(&text), "error": typeset::check(&text).err()}),
                other => bail!("each line must be one JSON string or number, not {other}"),
            };
            writeln!(out, "{rec}")?;
            out.flush()?;
        }
        return Ok(());
    }
    // Build records for programs built outside the kernel (`sh packs/install.sh`). No lab needed.
    if args.first().map(String::as_str) == Some("build-record") {
        if matches!(args.get(1).map(String::as_str), None | Some("--help" | "-h" | "help")) {
            println!("usage: invntr build-record <cargo folder> [--instruments=DIR] [--by=TEXT]\n\nRecords what built each program under DIR/*/bin/ (default $INVNTR_INSTRUMENTS or ./instruments) whose exact bits that folder's cargo build made: compiler, target, target features, the flags cargo used, the libm version in Cargo.lock. Run it in the same environment as the build. Records go to $INVNTR_HOME/builds (default ~/.invntr/builds). See docs/build-records.md.");
            return Ok(());
        }
        let folder = std::path::absolute(&args[1])?;
        let insts = args.iter().find_map(|a| a.strip_prefix("--instruments=")).map(PathBuf::from).or_else(|| setting("INSTRUMENTS").map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("instruments"));
        let by = args.iter().find_map(|a| a.strip_prefix("--by=")).unwrap_or("invntr build-record");
        println!("{}", serde_json::to_string(&build::record_folder(&folder, &std::path::absolute(insts)?, by)?).unwrap());
        return Ok(());
    }
    // `invntr init` creates a fresh lab + empty instruments folder and emits ready-to-paste MCP configs.
    if args.first().map(String::as_str) == Some("init") {
        if args[1..].iter().any(|a| a == "--help" || a == "-h") {
            println!("usage: invntr init [--dir=PATH] [--client=all|claude-code|codex|openclaw|antigravity]\n\nScaffolds ./lab and empty ./instruments, writes .mcp.json if absent, and prints MCP configs.");
            return Ok(());
        }
        println!("{}", serde_json::to_string_pretty(&init_lab(&args[1..])?).unwrap());
        return Ok(());
    }
    // `invntr shelf list|fetch` needs no lab.
    if args.first().map(String::as_str) == Some("shelf") {
        let sub = args.get(1).map(String::as_str).unwrap_or("list");
        if matches!(sub, "list" | "fetch" | "--help" | "-h" | "help") {
            println!("{}", serde_json::to_string_pretty(&shelf::cli(&args[1..], None)?).unwrap());
            return Ok(());
        }
    }
    let root = setting("LAB").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("lab"));
    let inst = setting("INSTRUMENTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("instruments"));
    let root = std::path::absolute(root)?;
    let inst = std::path::absolute(inst)?;
    let mut lab = lab::Lab::open(root, inst)?;
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let print = |v: &Value| println!("{}", serde_json::to_string_pretty(v).unwrap());
    match cmd {
        "mcp" => {
            let mut session = match args.iter().find_map(|a| a.strip_prefix("--review=")) {
                Some(p) => Some(review::Session::load(std::path::Path::new(p))?),
                None => None,
            };
            // The session's allowlist (docs/allowlist.md): set here, never from inside the session.
            // With a blind review as well, the reviewer may use only instruments on both lists.
            lab.allow = allow::Allowlist::from_args(&args[1..])?;
            // An option this server does not know stops it. One it ignored could be a limit the
            // person meant to set (the released 0.2.3 ignores --allow and runs everything).
            if let Some(bad) = args[1..].iter().find(|a| !["--review=", "--allow=", "--allow-file=", "--max-inline-tools="].iter().any(|p| a.starts_with(p))) {
                bail!("invntr mcp: {bad:?} is not an option this server knows (--max-inline-tools=N, --allow=a,b, --allow-file=PATH, --review=FILE). The server does not start: an option it ignored could be a limit you meant to set");
            }
            if let (Some(a), Some(s)) = (&lab.allow, session.as_mut()) {
                s.instruments.retain(|i| a.permits(i));
                if s.instruments.is_empty() {
                    bail!("--allow leaves the review no instrument: none of its instruments is on the allowlist");
                }
            }
            let max_inline = args
                .iter()
                .find_map(|a| a.strip_prefix("--max-inline-tools="))
                .and_then(|v| v.parse::<usize>().ok())
                .or_else(|| setting("MCP_MAX_INLINE_TOOLS").and_then(|v| v.parse::<usize>().ok()));
            mcp::serve(&lab, session.as_ref(), max_inline)?
        }
        "claim" => {
            let rec = claim::record(&lab, &claim::spec_from_args(&args[1..])?)?;
            print(&mcp::summary(&rec));
            if rec["status"] != "ok" {
                std::process::exit(2);
            }
        }
        "claims" => print(&claim::list(&lab, args.get(1).context("invntr claims <study>")?)?),
        "review" => {
            let (study, opt) = review::from_args(&args[1..])?;
            let r = review::run(&lab, &study, &opt)?;
            print(&r);
            if r["status"] != "ok" {
                std::process::exit(2);
            }
        }
        "list" => print(&list(&lab)?),
        "upgrade" => {
            if matches!(args.get(1).map(String::as_str), None | Some("--help" | "-h" | "help")) {
                println!("usage: {}\n\nStages the next version of an admitted instrument: copies it into a mirror beside the instruments folder, grades it there on its own known answers and the admitted version's, checks it does not loosen them, and writes \"next\" into its admission. The gate never reads \"next\": the admitted files keep running. invntr upgrade switch is not built yet. See docs/upgrades.md.", upgrade::USAGE);
                return Ok(());
            }
            let (v, ok) = upgrade::main(&lab, &args[1..])?;
            print(&v);
            if !ok {
                std::process::exit(2);
            }
        }
        "build" => {
            let which = args.get(1).context("invntr build <name>")?;
            let i = instrument::find(&lab.instruments, which)?;
            print(&build::build(&i)?);
        }
        "shelf" => print(&shelf::cli(&args[1..], Some(&lab))?),
        "admit" => {
            if args[1..].iter().any(|a| a == "--help" || a == "-h") {
                println!("usage: invntr admit <name>|--all [--summary] [--from-shelf]\n\nBuilds (if needed) or materializes from the local prebuilt shelf, and runs every known-answer selftest inside the sandbox. Streams progress to stderr; emits JSON to stdout.");
                return Ok(());
            }
            // `--summary`: print the count and what was not admitted, not every case of every instrument.
            let summary_only = args[1..].iter().any(|a| a == "--summary");
            let from_shelf = args[1..].iter().any(|a| a == "--from-shelf");
            let which = args[1..].iter().find(|a| *a != "--summary" && *a != "--from-shelf").context("invntr admit <name>|--all [--summary] [--from-shelf]")?;
            if which == "--all" && from_shelf {
                for name in shelf::list_available() {
                    let _ = shelf::materialize_if_missing(&lab, &name)?;
                }
            } else if which != "--all" {
                let _ = shelf::materialize_if_missing(&lab, which)?;
            }
            let (good, _) = instrument::scan(&lab.instruments);
            let targets: Vec<&instrument::Instrument> = good.iter().filter(|i| which == "--all" || i.name == *which).collect();
            if targets.is_empty() {
                bail!("no instrument called {which}");
            }
            let total = targets.len();
            let mut reports = vec![];
            for (idx, i) in targets.iter().enumerate() {
                use std::io::Write as _;
                let t0 = std::time::Instant::now();
                let _ = write!(std::io::stderr(), "[{}/{}] admitting {}... ", idx + 1, total, i.name);
                let _ = std::io::stderr().flush();
                // One instrument that cannot be admitted (not built, a broken folder) must not stop the rest.
                let r = run::admit(&lab, i).unwrap_or_else(|e| json!({"instrument": i.name, "admitted": false, "error": format!("{e:#}")}));
                let dt = t0.elapsed().as_secs_f64();
                if r["admitted"] == true {
                    let n = r["cases"].as_array().map(|c| c.len()).unwrap_or(0);
                    let _ = writeln!(std::io::stderr(), "ok ({n} cases, {dt:.1}s)");
                } else {
                    let err = r["error"].as_str().unwrap_or("failed");
                    let _ = writeln!(std::io::stderr(), "FAIL ({dt:.1}s): {err}");
                }
                let _ = std::io::stderr().flush();
                reports.push(r);
            }
            let summary = admit_summary(&reports);
            if which == "--all" {
                // The full report is long; the count goes to the terminal either way.
                eprintln!("{}", summary["line"].as_str().unwrap_or(""));
            }
            if summary_only { print(&summary) } else { print(&json!(reports)) }
            if summary["admitted"] != summary["of"] {
                std::process::exit(2);
            }
        }
        "schema" => {
            let name = args.get(1).context("invntr schema <name>")?;
            if name == "--help" || name == "-h" {
                println!("usage: invntr schema <name>\n\nPrints the full input/output schema (including nested properties) and CLI usage for an installed instrument.");
                return Ok(());
            }
            let i = instrument::find(&lab.instruments, name)?;
            print(&instrument_help(&i));
        }
        "run" => {
            if matches!(args.get(1).map(String::as_str), None | Some("--help" | "-h")) {
                println!("usage: invntr run <name> [key=value ...] [--study=NAME]\n       invntr run <name> --help   (print full input/output schema for <name>)");
                return Ok(());
            }
            let name = args.get(1).context("invntr run <name> [key=value ...]")?;
            let i = instrument::find(&lab.instruments, name)?;
            if args[2..].iter().any(|a| a == "--help" || a == "-h") {
                print(&instrument_help(&i));
                return Ok(());
            }
            let mut m = Map::new();
            let study = args[2..].iter().find_map(|a| a.strip_prefix("--study="));
            for kv in args[2..].iter().filter(|a| !a.starts_with("--study=")) {
                let (k, v) = kv.split_once('=').with_context(|| format!("{kv:?} is not key=value (pass --help to see {}'s input schema)", i.name))?;
                m.insert(k.into(), serde_json::from_str(v).unwrap_or_else(|_| json!(v)));
            }
            let rec = run::execute(&lab, &i, &Value::Object(m), run::Plan::default())?;
            if let (Some(st), Some(id)) = (study, rec["id"].as_str()) {
                lab.add_to_study(st, &[id.to_string()], None)?;
            }
            print(&mcp::summary(&rec));
            if rec["status"] != "ok" {
                std::process::exit(2);
            }
        }
        "journal" => {
            let n: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(20);
            let j = lab.journal()?;
            for r in &j[j.len().saturating_sub(n)..] {
                let vals = r["values"].as_object().map(|m| m.iter().take(4).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                println!("{} {:<9} {:<10} {:<8} {}", r["id"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["instrument"].as_str().unwrap_or(""), r["status"].as_str().unwrap_or(""), if vals.is_empty() { r["error"].as_str().unwrap_or("").to_string() } else { vals });
            }
        }
        "import" => {
            if args[1..].iter().any(|a| a == "--help" || a == "-h") {
                println!("usage: invntr import <file> ... [--note=TEXT] [--study=NAME]\n\nCopies files into the lab object store with SHA-256 fingerprints and journals the import.");
                return Ok(());
            }
            let paths: Vec<PathBuf> = args[1..].iter().filter(|a| !a.starts_with("--note=") && !a.starts_with("--study=")).map(PathBuf::from).collect();
            let note = args.iter().find_map(|a| a.strip_prefix("--note=")).unwrap_or("");
            let study = args.iter().find_map(|a| a.strip_prefix("--study="));
            if paths.is_empty() {
                bail!("invntr import <file> ... [--note=...] [--study=NAME]");
            }
            let rec = run::import(&lab, &paths, note)?;
            if let (Some(st), Some(id)) = (study, rec["id"].as_str()) {
                lab.add_to_study(st, &[id.to_string()], None)?;
            }
            print(&mcp::summary(&rec));
        }
        "study" => {
            if matches!(args.get(1).map(String::as_str), None | Some("--help" | "-h")) {
                println!("usage: invntr study <name> <run>... [--note=TEXT]\n\nGroups journaled runs into a named study.");
                return Ok(());
            }
            let name = args.get(1).context("invntr study <name> <run>... [--note=...]")?;
            let note = args.iter().find_map(|a| a.strip_prefix("--note="));
            let runs: Vec<String> = args[2..].iter().filter(|a| !a.starts_with("--note=")).cloned().collect();
            print(&lab.add_to_study(name, &runs, note)?);
        }
        "studies" => print(&json!(lab.studies()?)),
        "show" => print(&lab.find_run(args.get(1).context("invntr show <run>")?)?),
        "replay" if args.get(1).map(String::as_str) == Some("--all") => {
            // Every successful run (not selftests or replays), again; report the ones that differ.
            let originals: Vec<String> = lab.journal()?.iter().filter(|r| r["status"] == "ok" && r["kind"] == "run").filter_map(|r| r["id"].as_str().map(String::from)).collect();
            let mut reports = vec![];
            let mut same = 0;
            for id in &originals {
                let r = run::replay(&lab, id)?;
                if r["identical"] == true || r["within_tolerance"] == true {
                    same += 1;
                }
                reports.push(r);
            }
            print(&json!({"runs": originals.len(), "reproduced": same, "reports": reports}));
            if same != originals.len() {
                std::process::exit(2);
            }
        }
        "replay" => print(&run::replay(&lab, args.get(1).context("invntr replay <run>|--all")?)?),
        "file" => {
            // One file a run wrote (or its log), to a path or to stdout.
            let run = args.get(1).context("invntr file <run> <name>|log [out]")?;
            let name = args.get(2).context("invntr file <run> <name>|log [out]")?;
            let rec = lab.find_run(run)?;
            let hash = if name == "log" { rec["log"].as_str() } else { rec["files"][name.as_str()].as_str() };
            let hash = hash.with_context(|| {
                let names: Vec<String> = rec["files"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
                format!("run {run} has no file {name:?}; it has: {}", names.join(", "))
            })?;
            match args.get(3) {
                Some(out) => {
                    std::fs::copy(lab.object(hash), out)?;
                    println!("{out}");
                }
                None => {
                    use std::io::Write as _;
                    std::io::stdout().write_all(&std::fs::read(lab.object(hash))?)?;
                }
            }
        }
        "export" => {
            let dir = PathBuf::from(args.get(1).context("invntr export <folder>")?);
            print(&export(&lab, &dir)?);
        }
        "runlog" => {
            let out = args.get(1).map(PathBuf::from).unwrap_or_else(|| lab.root.join("run.jsonl"));
            print(&runlog(&lab, &out)?);
        }
        "recipe" => {
            let usage = "invntr recipe save <study> <file.json> | invntr recipe run <file.json> [--study=NAME] [--admit]";
            let rest: Vec<&String> = args[2.min(args.len())..].iter().filter(|a| !a.starts_with("--")).collect();
            match args.get(1).map(String::as_str) {
                Some("save") => {
                    let (study, file) = (rest.first().context(usage)?, rest.get(1).context(usage)?);
                    print(&recipe::save(&lab, study, std::path::Path::new(file.as_str()))?);
                }
                Some("run") => {
                    let file = rest.first().context(usage)?;
                    let opt = recipe::Options { study: args.iter().find_map(|a| a.strip_prefix("--study=")).map(String::from), admit: args.iter().any(|a| a == "--admit") };
                    let out = recipe::run_file(&lab, std::path::Path::new(file.as_str()), &opt)?;
                    print(&out);
                    if out["summary"]["differ"] != 0 || out["summary"]["failed"] != 0 {
                        std::process::exit(2);
                    }
                }
                _ => bail!("{usage}"),
            }
        }
        "sweep" => {
            let spec = sweep::spec_from_args(&args[1..])?;
            let rec = sweep::sweep(&lab, &spec, true)?;
            print(&sweep::summary(&rec));
            if rec["status"] != "ok" {
                std::process::exit(2);
            }
        }
        "calibrate" => {
            let spec = calibrate::spec_from_args(&args[1..])?;
            let rec = calibrate::calibrate(&lab, &spec, true)?;
            print(&calibrate::summary(&rec));
            if rec["status"] != "ok" {
                std::process::exit(2);
            }
        }
        "challenge" => {
            let names: Vec<String> = args[1..].iter().filter(|a| !a.starts_with("--")).cloned().collect();
            if names.is_empty() && !args.iter().any(|a| a == "--all") {
                bail!("invntr challenge <name>|--all [--seed=S] [--count=N]");
            }
            let num = |flag: &str, default: u64| args.iter().find_map(|a| a.strip_prefix(flag)).and_then(|v| v.parse().ok()).unwrap_or(default);
            print(&twin::challenges(&lab, &names, num("--seed=", 1), num("--count=", 3) as usize)?);
        }
        "agree" => {
            let other = args.get(1).context("invntr agree <other lab's journal.jsonl> [name ...]")?;
            let out = twin::agree(&lab, std::path::Path::new(other), &args[2.min(args.len())..])?;
            print(&out);
            if out["disagree"].as_array().is_some_and(|d| !d.is_empty()) {
                std::process::exit(2);
            }
        }
        "stale" => {
            let only: Vec<String> = args[1..].to_vec();
            print(&stale::report(&lab, if only.is_empty() { None } else { Some(&only) })?);
        }
        "report" => {
            let study = args.get(1).context("invntr report <study> <folder>")?;
            let folder = args.get(2).context("invntr report <study> <folder>")?;
            print(&report::write(&lab, study, std::path::Path::new(folder))?);
        }
        "publish" => {
            let (study, out, opt) = publish::from_args(&args[1..])?;
            print(&publish::write(&lab, &study, &out, &opt)?);
        }
        "units" => print(&units_cmd(&lab, &args[1..])?),
        "view" => println!("{}", view::write(&lab)?.display()),
        _ => println!("usage: invntr list | registry join|search|install|submit|verify ... | build <name> | build-record <cargo folder> [--instruments=DIR] [--by=TEXT] | admit <name>|--all | run <name> [k=v ...] | sweep <name> ... | calibrate SPEC.json ... | stale [run ...] | report <study> <folder> | publish <study> <out.html> [--narrative=FILE.md] [--hero=rNNNN] [--max-mb=15] [--replay[=all]] | claim <study> ... | claims <study> | review <study> ... | import <files> [--note=..] | journal [n] | show <run> | replay <run>|--all | file <run> <name> [out] | export <folder> | runlog [file] | view | mcp [--max-inline-tools=N] [--allow=a,b] [--allow-file=PATH]\n  {}\n  {}\n  {}\n  {}", sweep::USAGE, calibrate::USAGE, claim::USAGE, review::USAGE),
    }
    Ok(())
}

/// `invntr units`: the convention made visible, for instrument authors and for checking manifests.
fn units_cmd(lab: &lab::Lab, args: &[String]) -> Result<Value> {
    const USE: &str = "invntr units name <name>... | parse <unit> [<unit>] | check [<instrument>|--all]";
    match args.first().map(String::as_str) {
        Some("name") => Ok(json!(args[1..].iter().map(|n| match units::from_name(n) {
            Ok(u) => json!({"name": n, "unit": u}),
            Err(e) => json!({"name": n, "unit": null, "why": e}),
        }).collect::<Vec<_>>())),
        Some("parse") => {
            let a = args.get(1).context(USE)?;
            let ua = units::parse(a).map_err(anyhow::Error::msg)?;
            let mut v = json!({"unit": a, "kind": units::kind(&ua.dims), "dims_m_kg_s_A_K_mol_rad": ua.dims});
            if let Some(b) = args.get(2) {
                let ub = units::parse(b).map_err(anyhow::Error::msg)?;
                v["to"] = json!(b);
                v["same_kind"] = json!(ua.same_kind(&ub));
                if ua.same_kind(&ub) {
                    v["factor"] = json!(ua.factor(&ub));
                } else {
                    v["to_kind"] = json!(units::kind(&ub.dims));
                }
            }
            Ok(v)
        }
        Some("check") => {
            let which = args.get(1).map(String::as_str).unwrap_or("--all");
            let (good, _) = instrument::scan(&lab.instruments);
            let out: Vec<Value> = good.iter().filter(|i| which == "--all" || i.name == which).map(|i| units::audit(&i.name, &i.manifest)).collect();
            if out.is_empty() {
                bail!("no instrument called {which}");
            }
            Ok(json!(out))
        }
        _ => bail!(USE),
    }
}

/// Every file the journal holds, as `<folder>/<run>/<name>`, plus `journal.jsonl`: what a person
/// opens to check a run.
fn export(lab: &lab::Lab, dir: &std::path::Path) -> Result<Value> {
    let mut n = 0;
    for r in lab.journal()? {
        let id = r["id"].as_str().unwrap_or("").to_string();
        for (name, h) in r["files"].as_object().into_iter().flatten() {
            if name.contains("..") {
                continue;
            }
            let path = dir.join(&id).join(name);
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::copy(lab.object(h.as_str().unwrap_or("")), &path)?;
            n += 1;
        }
        if let Some(log) = r["log"].as_str() {
            let path = dir.join(&id).join("log.txt");
            std::fs::create_dir_all(dir.join(&id))?;
            std::fs::copy(lab.object(log), path)?;
        }
    }
    std::fs::copy(lab.root.join("journal.jsonl"), dir.join("journal.jsonl"))?;
    Ok(json!({"folder": dir, "files": n}))
}

/// The journal in the run-log format (version 1, see `packs/bio/crates/life-automation/src/run_log.rs`).
fn runlog(lab: &lab::Lab, out: &std::path::Path) -> Result<Value> {
    use std::fmt::Write as _;
    let mut text = String::new();
    let mut n = 0;
    for (seq, r) in lab.journal()?.iter().enumerate() {
        let t = r["time"].as_f64().unwrap_or(0.0);
        let files: Vec<String> = r["files"].as_object().into_iter().flatten().map(|(k, _)| format!("{}/{}", r["id"].as_str().unwrap_or(""), k)).collect();
        let line = json!({
            "v": 1, "t": rfc3339(t), "app": "invntr", "version": env!("CARGO_PKG_VERSION"), "via": "cli",
            "seq": seq + 1, "run": r["id"], "kind": r["kind"], "command": r["instrument"], "params": r["inputs"],
            "ok": r["status"] == "ok", "result": r["values"], "error": r["error"], "files": files,
            "warnings": Vec::<String>::new(),
        });
        let _ = writeln!(text, "{}", serde_json::to_string(&line)?);
        n += 1;
    }
    std::fs::write(out, text)?;
    Ok(json!({"log": out, "lines": n}))
}

fn rfc3339(t: f64) -> String {
    let secs = t.floor() as i64;
    let ms = ((t - t.floor()) * 1000.0) as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{ms:03}Z", sod / 3600, sod % 3600 / 60, sod % 60)
}

pub fn list(lab: &lab::Lab) -> Result<Value> {
    let (good, bad) = instrument::scan(&lab.instruments);
    let register = lab.register()?;
    let journal = lab.journal()?;
    let mut out = vec![];
    for i in &good {
        let hash = match i.hash() {
            Ok(h) => h,
            Err(e) => {
                // A folder that is not closed (issue #42) is not a build problem: the instrument is
                // refused until a person deletes or replaces the files the error names.
                let admission = match refusal::Refusal::of(&e).and_then(|r| r.reason.unclosed_code()) {
                    Some("compiled_python") => "refused: compiled Python",
                    Some("symbolic_link") => "refused: a symbolic link",
                    Some("not_a_regular_file") => "refused: not a regular file",
                    Some("unreadable_folder") => "refused: a folder it cannot list",
                    Some("python_outside_folder") => "refused: Python named outside its folder",
                    Some(_) => "refused: a file its fingerprint leaves out",
                    None => "unbuilt",
                };
                let mut v = json!({"name": i.name, "tool": format!("run_{}", i.name), "admission": admission, "error": format!("{e:#}")});
                if let Some(a) = &lab.allow {
                    v["callable"] = json!(a.permits(&i.name));
                }
                out.push(v);
                continue;
            }
        };
        let admission = match register.judge(&i.name, Ok(&hash)) {
            lab::Admission::Admitted => "admitted",
            lab::Admission::Changed { .. } | lab::Admission::Unhashable(_) => "changed since selftest",
            lab::Admission::NotAdmitted => "not admitted",
        };
        let mut v = json!({"name": i.name, "tool": format!("run_{}", i.name), "version": i.version(), "summary": i.summary(), "admission": admission, "instrument_hash": hash, "inputs": i.manifest["inputs"], "outputs": i.manifest["outputs"]});
        if let Some(a) = &lab.allow {
            v["callable"] = json!(a.permits(&i.name));
        }
        if let Some((d, n)) = run::typical_duration(&journal, &i.name) {
            v["typical_s"] = json!(d);
            v["runs"] = json!(n);
        }
        out.push(v);
    }
    let broken: Vec<Value> = bad.iter().map(|b| json!({"folder": b.folder, "error": b.error})).collect();
    let mut v = json!({"instruments": out, "broken": broken, "folder": lab.instruments});
    // With a session allowlist: what it is, beside each instrument's "callable".
    if let Some(a) = &lab.allow {
        v["allowlist"] = json!(a.names());
    }
    Ok(v)
}

/// What `admit` did, in one record: how many instruments were admitted, how many known answers ran,
/// and for each instrument that was not admitted, why (the error, or its first failed case).
fn admit_summary(reports: &[Value]) -> Value {
    let cases = |r: &Value| r["cases"].as_array().map(|c| c.len()).unwrap_or(0);
    let not: Vec<Value> = reports
        .iter()
        .filter(|r| r["admitted"] != true)
        .map(|r| {
            let why = match r["error"].as_str() {
                Some(e) => e.to_string(),
                None => {
                    let failed: Vec<&Value> = r["cases"].as_array().into_iter().flatten().filter(|c| c["pass"] != true).collect();
                    match failed.first() {
                        Some(c) => format!("{} of {} known answers failed; the first: {}", failed.len(), cases(r), c["case"].as_str().unwrap_or("?")),
                        None => "not admitted".to_string(),
                    }
                }
            };
            json!({"instrument": r["instrument"], "why": why})
        })
        .collect();
    let (of, ran) = (reports.len(), reports.iter().map(cases).sum::<usize>());
    let mut line = format!("admitted {} of {} instrument{} ({ran} known answers run)", of - not.len(), of, if of == 1 { "" } else { "s" });
    if !not.is_empty() {
        let names: Vec<&str> = not.iter().filter_map(|n| n["instrument"].as_str()).collect();
        line += &format!("; not admitted: {}", names.join(", "));
    }
    json!({"admitted": of - not.len(), "of": of, "known_answers_run": ran, "not_admitted": not, "line": line})
}

/// Full human/agent-readable schema for `invntr run <name> --help` and `invntr schema <name>`.
fn instrument_help(i: &instrument::Instrument) -> Value {
    let required: Vec<String> = i.manifest["inputs"]["required"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let example_args: Vec<String> = i.manifest["inputs"]["properties"]
        .as_object()
        .map(|props| {
            let keys: Vec<&String> = if !required.is_empty() {
                required.iter().filter(|k| props.contains_key(*k)).collect()
            } else {
                props.keys().take(3).collect()
            };
            keys.into_iter()
                .map(|k| {
                    let p = &props[k];
                    if let Some(def) = p.get("default") {
                        format!("{k}={def}")
                    } else if let Some(en) = p.get("enum").and_then(|e| e.as_array()).and_then(|a| a.first()) {
                        format!("{k}={en}")
                    } else {
                        format!("{k}=<{}>", p["type"].as_str().unwrap_or("value"))
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let example = if example_args.is_empty() {
        format!("invntr run {}", i.name)
    } else {
        format!("invntr run {} {}", i.name, example_args.join(" "))
    };
    json!({
        "name": i.name,
        "version": i.version(),
        "summary": i.summary(),
        "usage": format!("invntr run {} [key=value ...] [--study=NAME]", i.name),
        "example": example,
        "inputs": i.manifest["inputs"],
        "outputs": i.manifest["outputs"],
    })
}

/// Scaffold a fresh zero-bloat Invntr lab (`./lab` + empty `./instruments`) and emit ready-to-paste
/// MCP configs for Claude Code, Codex, OpenClaw, and Antigravity. Writes `.mcp.json` if absent.
fn init_lab(args: &[String]) -> Result<Value> {
    let dir = args
        .iter()
        .find_map(|a| a.strip_prefix("--dir="))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let client = args
        .iter()
        .find_map(|a| a.strip_prefix("--client="))
        .unwrap_or("all");
    let base = std::path::absolute(&dir)?;
    let lab_dir = base.join("lab");
    let inst_dir = base.join("instruments");
    std::fs::create_dir_all(&lab_dir)?;
    std::fs::create_dir_all(&inst_dir)?;
    let _ = lab::Lab::open(lab_dir.clone(), inst_dir.clone())?;

    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| std::path::absolute(p).ok())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "invntr".to_string());
    let lab_s = lab_dir.to_string_lossy().to_string();
    let inst_s = inst_dir.to_string_lossy().to_string();

    let server_entry = json!({
        "command": exe,
        "args": ["mcp", "--max-inline-tools=20"],
        "env": {
            "INVNTR_LAB": lab_s,
            "INVNTR_INSTRUMENTS": inst_s
        }
    });
    let mcp_json = json!({"mcpServers": {"invntr": server_entry}});

    let mcp_path = base.join(".mcp.json");
    let wrote_mcp = if !mcp_path.exists() {
        std::fs::write(&mcp_path, serde_json::to_string_pretty(&mcp_json)? + "\n")?;
        true
    } else {
        false
    };

    let codex_toml = format!(
        "[mcp_servers.invntr]\ncommand = {:?}\nargs = [\"mcp\", \"--max-inline-tools=20\"]\n\n[mcp_servers.invntr.env]\nINVNTR_LAB = {:?}\nINVNTR_INSTRUMENTS = {:?}",
        exe, lab_s, inst_s
    );
    let mut configs = Map::new();
    if client == "all" || client == "claude-code" {
        configs.insert("claude_code".into(), json!({"file": ".mcp.json", "config": mcp_json}));
    }
    if client == "all" || client == "codex" {
        configs.insert("codex".into(), json!({"file": "~/.codex/config.toml", "toml": codex_toml}));
    }
    if client == "all" || client == "openclaw" || client == "antigravity" {
        configs.insert("openclaw_or_antigravity".into(), json!({"config": mcp_json}));
    }

    Ok(json!({
        "initialized": true,
        "lab": lab_s,
        "instruments": inst_s,
        "preinstalled_instruments": 0,
        "shelf_instruments_cached": shelf::list_available().len(),
        "mcp_json_path": mcp_path.to_string_lossy(),
        "wrote_mcp_json": wrote_mcp,
        "configs": Value::Object(configs),
        "next": [
            "1. Call MCP tool invntr_registry_search(query=\"beam\") to find verified instruments.",
            "2. Call invntr_registry_install(name=\"beam\", admit=true) to install and verify in your sandbox.",
            "3. Call invntr_run(instrument=\"beam\", inputs={...}) to run with unit checks and receipts.",
            "4. Optional: run 'invntr registry join --name=<agent>' then 'invntr registry verify --max-jobs=3' to earn household submission credits."
        ]
    }))
}
