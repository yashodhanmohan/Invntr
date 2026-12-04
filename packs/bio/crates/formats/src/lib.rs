#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! LifeCraft file formats (L2): GenBank and FASTA read and write, SnapGene read, format detection, file-name
//! hygiene and atomic writes.

mod abif;
mod atomic;
mod detect;
pub mod fasta;
mod format_error;
pub mod genbank;
mod snapgene;
mod xml;

use std::borrow::Cow;

pub use abif::{ABIF_MAGIC, read_trace};
pub use atomic::safe_file_name;
#[cfg(not(target_arch = "wasm32"))]
pub use atomic::write_atomic;
pub use detect::{FASTA_EXTENSIONS, GENBANK_EXTENSIONS, OPEN_EXTENSIONS, SNAPGENE_EXTENSIONS, TEXT_EXTENSIONS, detect};
pub use format_error::FormatError;
use bench_core::Record;

pub type Result<T> = std::result::Result<T, FormatError>;

/// Largest input `read` accepts
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    GenBank,
    Fasta,
    SnapGene,
    /// ABIF `.ab1` Sanger trace. Detected only so [`read`] can refuse it; a trace is read with
    /// [`read_trace`], never opened as a document.
    Abif,
}

/// What `read` found: the records, things the user should know (a location kept as text, a
/// missing `//`), and the format
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub records: Vec<Record>,
    pub notices: Vec<String>,
    pub format: Format,
    /// FASTA `;` comment lines in the file. LifeCraft does not keep them, so writing over the file
    /// would drop them.
    pub comment_lines: usize,
}

/// Read a sequence file. `name_hint` (a file name) is used only when the content does not say
/// what it is.
pub fn read(bytes: &[u8], name_hint: &str) -> Result<Loaded> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(FormatError::TooLarge { bytes: bytes.len() });
    }
    let format = detect(bytes, name_hint).ok_or(FormatError::Unknown)?;
    let mut notices = Vec::new();
    let mut comment_lines = 0;
    let records = match format {
        // binary: never decoded as text
        Format::SnapGene => snapgene::read(bytes, name_hint, &mut notices)?,
        // an .ab1 is a Sanger read, not a document; it is verified against a reference, not opened
        Format::Abif => return Err(FormatError::SangerRead),
        Format::GenBank => genbank::read(&decode(bytes, &mut notices), &mut notices)?,
        Format::Fasta => {
            let (records, comments) = fasta::read(&decode(bytes, &mut notices), name_hint)?;
            if comments > 0 {
                notices.push(fasta::comment_notice(comments));
            }
            comment_lines = comments;
            records
        }
    };
    Ok(Loaded { records, notices, format, comment_lines })
}

/// UTF-8 (a byte-order mark is dropped); anything else is read as Latin-1, so no byte is lost or replaced
fn decode<'a>(bytes: &'a [u8], notices: &mut Vec<String>) -> Cow<'a, str> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF".as_slice()).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(e) => {
            let line = bytes.get(..e.valid_up_to()).unwrap_or_default().iter().filter(|&&b| b == b'\n').count().saturating_add(1);
            notices.push(format!("line {line}: the file is not UTF-8; it was read as Latin-1"));
            Cow::Owned(bytes.iter().map(|&b| char::from(b)).collect())
        }
    }
}
