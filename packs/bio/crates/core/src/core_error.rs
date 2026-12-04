/// Errors from the document model
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    /// A GenBank location that is malformed or does not fit the sequence
    #[error("location {text:?}: {msg}")]
    Location { text: String, msg: String },
    /// A sequence edit that can't be made (a position past the end, a range that runs backwards
    /// on a linear sequence, bases that aren't DNA); the record is left as it was
    #[error("edit: {msg}")]
    Edit { msg: String },
}
