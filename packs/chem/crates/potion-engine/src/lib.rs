//! PotionCraft's engine: the session (document, selection, undo) and the command registry that
//! every menu, shortcut, CLI call and agent goes through.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod commands;
pub mod document;
pub mod draw_cmds;
pub mod edit_cmds;
mod error;
pub mod file_cmds;
pub mod geometry;
pub mod info_cmds;
pub mod list_cmds;
pub mod nmr;
pub mod nmr_cmds;
pub mod scheme_cmds;
pub mod session;
pub mod stoich_cmds;

pub use commands::{CommandSpec, command_specs, execute, execute_request, find, list};
pub use document::{DOCUMENT_EXT, DOCUMENT_VERSION, Document};
pub use error::EngineError;
pub use info_cmds::{info, inspect};
pub use bench_chem as chem;
pub use bench_depict as depict;
pub use bench_nmr as nmr_core;
pub use session::{Selection, Session};

pub type Result<T> = std::result::Result<T, EngineError>;

/// Version string shown in About, `--version` and window titles.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
