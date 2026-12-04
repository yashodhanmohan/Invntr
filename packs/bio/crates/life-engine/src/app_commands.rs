//! Application-level commands.

use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always};
use crate::{Result, Session, VERSION, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!("app.about", "About LifeCraft", [], None, "{} → {name, version}", always, about)]
}

fn about(_: &mut Session, _: &J) -> Result<J> {
    Ok(json!({"name": "LifeCraft", "version": VERSION}))
}
