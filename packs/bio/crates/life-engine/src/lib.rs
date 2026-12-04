#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The LifeCraft engine (L3): the session of open documents and the command registry. Every
//! user-visible action is a command with a stable id; the menus, shortcuts, CLI, control channel
//! and MCP server all dispatch them through [`execute`]. Command params and results use 1-based
//! inclusive coordinates; the model underneath is 0-based half-open.

mod app_commands;
mod args;
mod clone_cmds;
pub mod commands;
mod digest_cmds;
pub mod document;
mod engine_error;
mod enzyme_cmds;
mod feature_cmds;
mod file_cmds;
mod find_cmds;
mod gel_cmds;
mod history_cmds;
mod inspect;
mod mutagenesis_cmds;
mod orf_cmds;
mod overlap_cmds;
mod pcr_cmds;
mod primer_cmds;
pub mod roadmap;
mod sanger_cmds;
mod seq_cmds;
pub mod session;
mod undo;

pub use clone_cmds::{DEFAULT_IIS, MAX_ASSEMBLIES};
pub use commands::{CommandSpec, command_specs, execute, find, list};
pub use document::{Attached, DocId, Document, Selection};
pub use engine_error::EngineError;
pub use file_cmds::{render, render_doc, save_via};
pub use inspect::inspect;
pub use sanger_cmds::{MAX_VERIFICATIONS, cut_why, export_via};
pub use session::{MAX_CUSTOM_ENZYMES, Session, WARNING_PREFIX, kind_name};
pub use undo::{MAX_BYTES as MAX_UNDO_BYTES, MAX_STEPS as MAX_UNDO_STEPS};

pub use bench_bio as bio;
pub use bench_core as core;
pub use bench_formats as formats;

pub type Result<T> = std::result::Result<T, EngineError>;

/// Version string shown in About, `--version` and window titles
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
