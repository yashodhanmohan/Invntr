#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    /// The input is bigger than [`crate::MAX_INPUT_BYTES`]
    #[error("the file is {bytes} bytes; LifeCraft opens files up to 64 MiB")]
    TooLarge { bytes: usize },
    /// The input is malformed; `line` is 1-based
    #[error("line {line}: {msg}")]
    Parse { line: usize, msg: String },
    /// A binary file (SnapGene) is malformed; `offset` is the byte where the problem starts
    #[error("byte {offset}: {msg}")]
    Binary { offset: usize, msg: String },
    /// Not a format LifeCraft knows
    #[error("not a GenBank, FASTA or SnapGene file")]
    Unknown,
    /// `read_trace` was given bytes that do not start with the ABIF magic
    #[error("this is not an ABIF (.ab1) Sanger file")]
    NotAbif,
    /// An ABIF file ends before its header or directory, or the directory runs off the end
    #[error("the ABIF file is truncated or its directory is out of range")]
    AbifTruncated,
    /// An ABIF tag is missing, its data runs off the end of the file, or its data is malformed
    /// (an odd length for 2-byte values, a negative peak position, a size over the caps)
    #[error("the ABIF tag {tag} is missing, malformed or out of range")]
    AbifBadTag { tag: String },
    /// An `.ab1` was handed to `read`: it is a Sanger read, not a document (verify it instead)
    #[error("this is a Sanger read (.ab1), not a sequence document; open the reference first, then verify the read against it")]
    SangerRead,
    #[error("I/O: {0}")]
    Io(String),
}
