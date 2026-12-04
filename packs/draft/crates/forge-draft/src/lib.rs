//! ForgeCraft's commands, moved off its copy of the drafting engine onto the shared one
//! (ForgeCraft `crates/engine/src/cmd/{fea,cadview}` @ bd7bfda9). They register through the
//! engine's app-command hook ([`specs`]) and keep their per-drawing state in
//! [`bench_draft_engine::AppData`].

// The modules were written inside the engine's `cmd` module: its helpers and the engine's
// types are what `super::` and `crate::` named there.
#[allow(unused_imports)]
pub(crate) use bench_draft_engine::cmd::*;
#[allow(unused_imports)]
pub(crate) use bench_draft_engine::*;

pub mod cadview;
pub mod fea;

/// ForgeCraft's commands, for [`bench_draft_engine::AppCommands::extra`].
pub fn specs() -> Vec<CommandSpec> {
    let mut v = fea::specs();
    v.extend(cadview::specs());
    v
}

/// Registers this crate's commands alone (its tests). A program using several command crates
/// builds one [`AppCommands`] with all of them instead: the engine takes the list once.
pub fn register_alone() {
    let _ = set_app_commands(AppCommands { extra: specs, without: &[] });
}
