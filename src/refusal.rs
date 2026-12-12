//! A refusal the MCP server can name: why a call was turned away, as a value, not as prose.
//!
//! The places that refuse a call (an unknown tool or instrument, a missing argument, arguments
//! outside `inputs`, a run id the journal lacks, a blind reviewer's limits) return this error
//! type. `mcp.rs` reads it back (`Refusal::of`) to give the caller a next step a script can
//! follow and to count the refusal by class in the telemetry. Its text is the same text the
//! error carried before, so the CLI and every message stay as they were.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// A tool name the server does not have.
    UnknownTool,
    /// An instrument name the lab does not have.
    UnknownInstrument,
    /// An instrument folder whose manifest cannot be read.
    BrokenInstrument,
    /// A run id the journal does not have.
    UnknownRun,
    /// A required argument was not given.
    MissingArgument,
    /// `invntr_run` was given keys besides `instrument` and `inputs`.
    StrayArguments,
    /// A blind reviewer asked for a tool, instrument or run outside the review.
    ReviewScope,
    /// A well-formed call to an instrument that is not on the session's allowlist (`allow.rs`).
    OutsideAllowlist,
    /// The instrument's folder is not closed (issue #42; `Instrument::closure`): compiled Python
    /// where Python would load it, a symbolic link, or another file the fingerprint leaves out.
    /// Not admitted or run until a person deletes or replaces them.
    CompiledPython,
    SymbolicLink,
    NotRegularFile,
    UnreadableFolder,
    PythonOutsideFolder,
    UnfingerprintedFile,
}

impl Reason {
    /// For a closed-folder refusal, its code: the record's `"refusal"` and the MCP reason.
    pub fn unclosed_code(self) -> Option<&'static str> {
        match self {
            Reason::CompiledPython => Some("compiled_python"),
            Reason::SymbolicLink => Some("symbolic_link"),
            Reason::NotRegularFile => Some("not_a_regular_file"),
            Reason::UnreadableFolder => Some("unreadable_folder"),
            Reason::PythonOutsideFolder => Some("python_outside_folder"),
            Reason::UnfingerprintedFile => Some("unfingerprinted_file"),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Refusal {
    pub reason: Reason,
    /// What the refusal is about: the tool, instrument, run or argument named.
    pub subject: String,
    pub msg: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for Refusal {}

impl Refusal {
    pub fn new(reason: Reason, subject: impl Into<String>, msg: impl Into<String>) -> anyhow::Error {
        anyhow::Error::new(Refusal { reason, subject: subject.into(), msg: msg.into() })
    }

    /// The refusal inside an error, if one is there (under any context added since).
    pub fn of(e: &anyhow::Error) -> Option<&Refusal> {
        e.chain().find_map(|c| c.downcast_ref::<Refusal>())
    }
}

/// A required string argument, or a `MissingArgument` refusal whose text is the old
/// `pass "<key>"`.
pub fn need_str<'a>(args: &'a serde_json::Value, key: &str) -> anyhow::Result<&'a str> {
    args[key].as_str().ok_or_else(|| Refusal::new(Reason::MissingArgument, key, format!("pass \"{key}\"")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn a_refusal_is_found_under_context_and_keeps_its_text() {
        let e = Refusal::new(Reason::UnknownRun, "r9", "no run called r9; invntr_journal lists the runs");
        assert_eq!(format!("{e:#}"), "no run called r9; invntr_journal lists the runs");
        let wrapped: anyhow::Result<()> = Err(e).context("while replaying");
        let wrapped = wrapped.unwrap_err();
        let r = Refusal::of(&wrapped).expect("found under context");
        assert_eq!((r.reason, r.subject.as_str()), (Reason::UnknownRun, "r9"));
        assert!(Refusal::of(&anyhow::anyhow!("plain")).is_none());
    }
}
