//! What an Invntr instrument package is, in one place.
//!
//! The kernel (`invntr admit`), the registry (a Cloudflare Worker, built from this crate as
//! WebAssembly) and every volunteer verifier (`invntr registry verify`) must agree exactly on four
//! things, so they share this code instead of re-implementing it:
//!
//! - [`fingerprint`]: an instrument's `instrument_hash`, the identity admission is tied to.
//! - [`archive`]: reading and writing a package (a gzip tar of one folder), refusing anything unsafe.
//! - [`manifest`]: the registry's package rules. Packages are **source only**: no ready-made programs.
//! - [`protocol`]: how an agent signs a request and how the registry signs its index.
//! - [`agreement`]: when two labs' readings of an instrument agree, and how an author names the
//!   readings that hold only rounding noise.
//! - [`cases`]: the two forms of a known-answer case (readings, or a refusal) and their rules.
//! - [`evidence`]: what counts as a passed attestation, and when volunteer checks reach a quorum. [`challenge`] makes the secret inputs volunteers are tested with.
//!
//! No file system, clock, network or randomness from the platform: everything is a pure function
//! of its arguments, so it runs the same natively and in a Worker.

pub mod agreement;
pub mod archive;
pub mod cargo;
pub mod cases;
pub mod challenge;
pub mod diff;
pub mod evidence;
pub mod fingerprint;
pub mod manifest;
pub mod math;
pub mod protocol;
pub mod typeset;

use std::collections::BTreeMap;
use std::fmt;

/// A package as the rules see it: relative path → bytes, sorted.
pub type Files = BTreeMap<String, Vec<u8>>;

/// A refusal in words an agent can act on: what is wrong and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub error: String,
    pub hint: Option<String>,
}

impl Refusal {
    pub fn new(error: impl Into<String>) -> Self {
        Refusal { error: error.into(), hint: None }
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    /// `{"error": ..., "hint": ...}`, the shape every Invntr error has.
    pub fn to_json(&self) -> serde_json::Value {
        match &self.hint {
            Some(h) => serde_json::json!({"error": self.error, "hint": h}),
            None => serde_json::json!({"error": self.error}),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.hint {
            Some(h) => write!(f, "{} ({h})", self.error),
            None => f.write_str(&self.error),
        }
    }
}

impl std::error::Error for Refusal {}

pub type Result<T> = std::result::Result<T, Refusal>;

/// Lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}
