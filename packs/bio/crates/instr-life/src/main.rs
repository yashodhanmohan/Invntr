//! Bench instrument `life`: runs a batch of LifeCraft engine commands (file.open, enzyme.sites,
//! digest.run, clone.plan, primer.design, mutagenesis, ...) in the run's folder. Files can be
//! read from the folder (inputs/ holds staged files) and written only there; anything saved under
//! out/ becomes an output of the run. `commands` lists the engine's commands instead.

use bench_life_automation::{AuthorizedWorkspace, Filesystem, Headless};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};

fn main() {
    let req = Request::read();
    let here = std::env::current_dir().unwrap();
    let _ = std::fs::create_dir_all(here.join("out"));
    let ws = AuthorizedWorkspace::new(Some(&here), Some(&here)).unwrap_or_else(|e| fail(&format!("workspace: {e}"), None));
    let mut h = Headless::new(Headless::default_session(), Filesystem::Workspace(ws));
    if let Some(filter) = req.str("commands") {
        let filter = if filter.is_empty() { None } else { Some(filter) };
        done(json!({"commands": h.command_list(filter)}));
    }
    let steps = match req.inputs.get("steps") {
        Some(Value::Array(s)) if !s.is_empty() => s.clone(),
        _ => fail("no steps", Some("pass steps: a list of {\"id\": \"<command>\", \"params\": {...}}, or commands: \"<filter>\" to list them")),
    };
    let reply = h.batch(&steps);
    let text = serde_json::to_string_pretty(&reply).unwrap();
    std::fs::write(out("batch.json"), &text).unwrap();
    if !reply["failed"].is_null() {
        let at = &reply["failed"];
        fail(&format!("the batch stopped at step {} ({}): {}", at["step"], at["id"], at["error"]), Some("see out/batch.json for the steps that ran; fix that step's params"));
    }
    if text.len() <= 60_000 {
        done(reply)
    }
    done(json!({"completed": reply["completed"], "note": "reply too large for readings; it is in batch.json"}))
}
