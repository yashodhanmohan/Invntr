//! MasonCraft's commands, moved off its copy of the drafting engine onto the shared one
//! (MasonCraft `crates/engine/src/cmd/{site,rules,flow,program}.rs` @ 483989c). They register
//! through the engine's app-command hook ([`specs`]).

// The modules were written inside the engine's `cmd` module: its helpers and the engine's
// types are what `super::` and `crate::` named there.
#[allow(unused_imports)]
pub(crate) use bench_draft_engine::cmd::*;
#[allow(unused_imports)]
pub(crate) use bench_draft_engine::*;
pub mod flow;
pub mod program;
pub mod rules;
pub mod sample;
pub mod scene3d;
pub mod site;

/// MasonCraft's commands, for [`bench_draft_engine::AppCommands::extra`].
pub fn specs() -> Vec<CommandSpec> {
    let mut v = site::specs();
    v.extend(rules::specs());
    v.extend(flow::specs());
    v.extend(program::specs());
    v.extend(scene3d::specs());
    v
}

/// Registers this crate's commands alone (its tests). A program using several command crates
/// builds one [`AppCommands`] with all of them instead: the engine takes the list once.
pub fn register_alone() {
    let _ = set_app_commands(AppCommands { extra: specs, without: &[] });
}
