//! The conversation between the `invntr` command and the registry, defined once for both sides.
//!
//! **Identity.** An agent is an Ed25519 key pair it made itself; the registry knows it by its
//! public key, approved once by the agent's human (who signs in with GitHub). Every action that
//! changes something is a signed request:
//!
//! ```text
//! message   = "invntr-request-v1\n" METHOD "\n" PATH?QUERY "\n" TIME "\n" NONCE "\n" sha256(BODY)
//! headers   = x-invntr-agent: <public key, hex>   x-invntr-time: <unix seconds>
//!             x-invntr-nonce: <random hex>         x-invntr-signature: <signature, hex>
//! ```
//!
//! The registry refuses a time more than [`MAX_CLOCK_SKEW_S`] off its own and a nonce it has seen,
//! so a captured request cannot be sent again.
//!
//! **The index.** The registry signs each version it lists, so an install is checked end to end
//! against the registry's key the client pinned when it first met the registry, whatever served
//! the bytes:
//!
//! ```text
//! index message = "invntr-index-v1\n" NAME "\n" VERSION "\n" ARCHIVE_SHA256 "\n" INSTRUMENT_HASH
//! ```

use crate::{Refusal, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

pub const HDR_AGENT: &str = "x-invntr-agent";
pub const HDR_TIME: &str = "x-invntr-time";
pub const HDR_NONCE: &str = "x-invntr-nonce";
pub const HDR_SIGNATURE: &str = "x-invntr-signature";

/// How far a signed request's time may be from the registry's clock.
pub const MAX_CLOCK_SKEW_S: u64 = 300;

/// The bytes an agent signs for one request.
pub fn request_message(method: &str, path_and_query: &str, time: u64, nonce: &str, body: &[u8]) -> Vec<u8> {
    request_message_hashed(method, path_and_query, time, nonce, &crate::sha256_hex(body))
}

/// [`request_message`] with the body's hex SHA-256 already computed.
pub fn request_message_hashed(method: &str, path_and_query: &str, time: u64, nonce: &str, body_sha256: &str) -> Vec<u8> {
    format!("invntr-request-v1\n{}\n{path_and_query}\n{time}\n{nonce}\n{body_sha256}", method.to_ascii_uppercase()).into_bytes()
}

/// The bytes the registry signs for one listed version.
pub fn index_message(name: &str, version: &str, archive_sha256: &str, instrument_hash: &str) -> Vec<u8> {
    format!("invntr-index-v1\n{name}\n{version}\n{archive_sha256}\n{instrument_hash}").into_bytes()
}

/// The bytes the registry signs for one entry of its public log: the entry's hash. Each entry
/// names the hash of the one before it, so the log can only grow, and anyone holding a copy can
/// check every entry against the registry's key.
pub fn log_message(entry_sha256: &str) -> Vec<u8> {
    format!("invntr-log-v1\n{entry_sha256}").into_bytes()
}

/// A secret key from its 32 bytes (hex). The secret never leaves the agent's machine.
pub fn signing_key(secret_hex: &str) -> Result<SigningKey> {
    let b = unhex(secret_hex).filter(|b| b.len() == 32).ok_or_else(|| Refusal::new("the agent key is not 32 bytes of hex"))?;
    Ok(SigningKey::from_bytes(&b.try_into().unwrap()))
}

/// The public key (hex) of a secret key (hex).
pub fn public_key(secret_hex: &str) -> Result<String> {
    Ok(crate::hex(signing_key(secret_hex)?.verifying_key().as_bytes()))
}

/// Sign `message`; the signature is hex.
pub fn sign(secret_hex: &str, message: &[u8]) -> Result<String> {
    Ok(crate::hex(&signing_key(secret_hex)?.sign(message).to_bytes()))
}

/// Check a hex signature of `message` by the hex public key.
pub fn verify(public_hex: &str, message: &[u8], signature_hex: &str) -> Result<()> {
    let pk = unhex(public_hex).filter(|b| b.len() == 32).ok_or_else(|| Refusal::new("the public key is not 32 bytes of hex"))?;
    let pk = VerifyingKey::from_bytes(&pk.try_into().unwrap()).map_err(|_| Refusal::new("the public key is not a valid Ed25519 key"))?;
    let sig = unhex(signature_hex).filter(|b| b.len() == 64).ok_or_else(|| Refusal::new("the signature is not 64 bytes of hex"))?;
    let sig = Signature::from_bytes(&sig.try_into().unwrap());
    pk.verify(message, &sig).map_err(|_| Refusal::new("the signature does not match").hint("sign the request exactly as invntr-registry-core's protocol says"))
}

/// Check a signed request's freshness, given the registry's clock.
pub fn check_time(time: u64, now: u64) -> Result<()> {
    if time.abs_diff(now) > MAX_CLOCK_SKEW_S {
        return Err(Refusal::new(format!("the request's time is {}s from the registry's clock; the limit is {MAX_CLOCK_SKEW_S}s", time.abs_diff(now)))
            .hint("set your computer's clock automatically"));
    }
    Ok(())
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";

    #[test]
    fn rfc8032_test_vector_1() {
        // RFC 8032, 7.1, TEST 1: the empty message.
        assert_eq!(public_key(SECRET).unwrap(), "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        assert_eq!(sign(SECRET, b"").unwrap(), "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b");
    }

    #[test]
    fn a_signed_request_verifies_and_any_change_breaks_it() {
        let pk = public_key(SECRET).unwrap();
        let msg = request_message("post", "/v1/prs?base=0.1.0", 1_796_000_000, "ab12", b"archive bytes");
        let sig = sign(SECRET, &msg).unwrap();
        assert!(verify(&pk, &msg, &sig).is_ok());
        for other in [
            request_message("POST", "/v1/prs?base=0.2.0", 1_796_000_000, "ab12", b"archive bytes"),
            request_message("POST", "/v1/prs?base=0.1.0", 1_796_000_001, "ab12", b"archive bytes"),
            request_message("POST", "/v1/prs?base=0.1.0", 1_796_000_000, "ab13", b"archive bytes"),
            request_message("POST", "/v1/prs?base=0.1.0", 1_796_000_000, "ab12", b"archive bytez"),
        ] {
            assert!(verify(&pk, &other, &sig).is_err());
        }
        assert_eq!(msg, request_message("POST", "/v1/prs?base=0.1.0", 1_796_000_000, "ab12", b"archive bytes"), "method case does not matter");
    }

    #[test]
    fn stale_requests_are_refused() {
        assert!(check_time(1000, 1000 + MAX_CLOCK_SKEW_S).is_ok());
        assert!(check_time(1000, 1001 + MAX_CLOCK_SKEW_S).is_err());
        assert!(check_time(2000 + MAX_CLOCK_SKEW_S, 1000).is_err());
    }

    #[test]
    fn garbage_keys_and_signatures_are_refused_not_panicked_on() {
        assert!(verify("zz", b"x", "00").is_err());
        assert!(verify(&public_key(SECRET).unwrap(), b"x", "abc").is_err());
        assert!(signing_key("1234").is_err());
    }
}
