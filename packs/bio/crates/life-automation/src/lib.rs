#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod bridge;
pub mod budgets;
pub mod headless;
pub mod replay;
pub mod rpc;
pub mod run_log;
pub mod security;
pub mod server;
pub mod workspace;

pub use bridge::BridgeClient;
mod filesystem;
pub use filesystem::Filesystem;
pub use headless::Headless;
pub use run_log::{RunLog, Via};
pub use server::{Backend, LifeCraftMcp};
pub use workspace::AuthorizedWorkspace;

mod automation_error;
pub use automation_error::AutomationError;
pub(crate) use automation_error::bad;
