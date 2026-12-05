//! Bench instrument `draft`: the drafting engine (2D drawings, dimensions, tables, DXF/DWG/PDF/
//! SVG/PNG) through the same command-line tool the use-case replays drove. `args` are that tool's
//! arguments, e.g. ["run", "--metric", "--cmd", "line {...}", "--save", "out/a.dxf"]; staged
//! files are under inputs/, outputs go under out/. Readings: the exit code and every stdout line
//! (parsed as JSON where it is JSON).

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};

/// An argument that looks like a file path must stay inside the run's folder.
fn check_path(a: &str) {
    let pathlike = !a.starts_with('-') && !a.contains(char::is_whitespace) && !a.contains('{');
    if pathlike && (a.starts_with('/') || a.starts_with('~') || a.split(['/', '\\']).any(|p| p == "..")) {
        fail(&format!("argument {a:?} leaves the run's folder"), Some("use relative paths: inputs/<file> to read, out/<file> to write"));
    }
}

/// Paths inside a `--cmd "<id> {json}"` (cad.view, datalink, import, plot, fea.save, ...).
fn check_json_paths(v: &Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if let (true, Some(p)) = (k == "path" || k.ends_with("Path") || k == "template", x.as_str()) {
                    if p.starts_with('/') || p.starts_with('~') || p.contains(':') || p.split(['/', '\\']).any(|s| s == "..") {
                        fail(&format!("path {p:?} in a command leaves the run's folder"), Some("use relative paths: inputs/<file> to read, out/<file> to write"));
                    }
                }
                check_json_paths(x);
            }
        }
        Value::Array(a) => a.iter().for_each(check_json_paths),
        _ => {}
    }
}

fn main() {
    // A copy of this program started to read or write a DWG file does only that.
    if let Some(code) = bench_draft_io::dwg_worker::serve_if_asked() {
        std::process::exit(code);
    }
    bench_draft_io::dwg_worker::use_own_worker();
    // One engine with every app's commands: ForgeCraft's fea.* and cad.view, MasonCraft's site.*,
    // place.*, rules, flow and programme commands.
    fn extra() -> Vec<bench_draft_engine::CommandSpec> {
        let mut v = bench_forge_draft::specs();
        v.extend(bench_mason_draft::specs());
        v
    }
    if let Err(e) = bench_draft_engine::set_app_commands(bench_draft_engine::AppCommands { extra, without: &[] }) {
        fail(&format!("commands: {e}"), None);
    }
    let clashes = bench_draft_engine::command_id_clashes();
    if !clashes.is_empty() {
        fail(&format!("command ids defined twice: {}", clashes.join(", ")), None);
    }
    // No settings folder: a run must not depend on whatever the machine's user configured.
    bench_draft_engine::settings_dir::set(None);
    let req = Request::read();
    let args: Vec<String> = match req.inputs.get("args") {
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect(),
        _ => fail("no args", Some("pass args: the drafting tool's arguments, e.g. [\"commands\"] or [\"run\", \"--metric\", \"--cmd\", \"line {...}\", \"--save\", \"out/a.dxf\"]")),
    };
    args.iter().for_each(|a| check_path(a));
    for w in args.windows(2) {
        if w[0] == "--cmd" {
            if let Some((_, json)) = w[1].split_once(char::is_whitespace) {
                if let Ok(v) = serde_json::from_str::<Value>(json.trim()) {
                    check_json_paths(&v);
                }
            }
        }
    }
    let _ = std::fs::create_dir_all("out");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = bench_draft_cli::run(args.iter(), &mut out, &mut err);
    let stdout = String::from_utf8_lossy(&out);
    let stderr = String::from_utf8_lossy(&err).to_string();
    std::fs::write("out/stdout.txt", stdout.as_bytes()).ok();
    // The tool prints one JSON document, or one result per line (`run`), or text.
    let lines: Vec<Value> = match serde_json::from_str::<Value>(&stdout) {
        Ok(v) => vec![v],
        Err(_) => stdout.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap_or_else(|_| json!(l))).collect(),
    };
    if code != 0 {
        let tail: Vec<&str> = stderr.lines().rev().take(8).collect();
        fail(&format!("exit {code}: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" | ")), Some("see the error; [\"commands\"] lists the engine's commands"));
    }
    // What the engine wrote for a person to read is kept as a file, not as a reading: it carries
    // timings and wording that are not the same from one machine to the next.
    std::fs::write("out/stderr.txt", stderr.as_bytes()).ok();
    let mut values = json!({"exit": code});
    if stdout.len() <= 60_000 {
        let mut lines = Value::Array(lines);
        without_timings(&mut lines);
        values["lines"] = lines;
    } else {
        values["note"] = json!("stdout too large for readings; it is in stdout.txt");
    }
    done(values)
}

/// How long a solve took is a fact about one machine on one day, not a reading: the run's own
/// record carries its duration. Take every `solveMs` out of what is reported.
fn without_timings(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.remove("solveMs");
            o.values_mut().for_each(without_timings);
        }
        Value::Array(a) => a.iter_mut().for_each(without_timings),
        _ => {}
    }
}
