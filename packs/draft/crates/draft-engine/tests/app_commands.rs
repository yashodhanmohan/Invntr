//! An app built on the shared core adds its own commands and leaves out shared groups
//! (`set_app_commands`). Its own test binary: the command list is built once per process.

use bench_draft_engine::cmd::{always, f64_req};
use bench_draft_engine::{AppCommands, CommandSpec, Group, Session, command_id_clashes, find_command, set_app_commands};
use serde_json::{Value, json};

fn double(_: &mut Session, p: &Value) -> bench_draft_engine::Result<Value> {
    Ok(json!({ "value": f64_req("demo.double", p, "x")? * 2.0 }))
}

fn demo_specs() -> Vec<CommandSpec> {
    let mut c = CommandSpec::new("demo.double", "Double", double);
    c.enabled = always;
    vec![c]
}

#[test]
fn an_app_adds_commands_and_leaves_out_groups() {
    set_app_commands(AppCommands { extra: demo_specs, without: &[Group::Lisp] }).unwrap();
    assert!(set_app_commands(AppCommands { extra: demo_specs, without: &[] }).is_err(), "set once");

    // The app's command runs like a shared one, through the same front door.
    let mut s = Session::new();
    assert_eq!(s.execute("demo.double", &json!({ "x": 21 })).unwrap()["value"], 42.0);
    assert!(s.execute("demo.double", &json!({})).is_err(), "the shared param helpers report bad input");

    // The left-out group is gone; the others stay.
    assert!(find_command("appload").is_none());
    assert!(find_command("tolerance").is_some());
    assert!(find_command("line").is_some());
    assert!(command_id_clashes().is_empty());

    // The list is fixed once in use.
    assert!(set_app_commands(AppCommands { extra: demo_specs, without: &[] }).is_err());
}
