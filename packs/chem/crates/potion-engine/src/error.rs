use bench_chem::ChemError;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}` (see `command.list`)")]
    UnknownCommand(String),
    #[error("`{cmd}` cannot run now: {why}")]
    Disabled { cmd: String, why: String },
    #[error("`{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    #[error(transparent)]
    Chem(#[from] ChemError),
    #[error("{0}")]
    Io(String),
}
