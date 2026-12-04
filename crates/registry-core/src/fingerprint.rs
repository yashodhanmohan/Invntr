//! An instrument's fingerprint (`instrument_hash`), exactly as the kernel computes it.
//!
//! ```text
//! tree = sha256( for rel in sorted(files): rel \0 sha256(file) \0 )   (skips __pycache__, .DS_Store, *.pyc)
//! hash = tree                                   when the manifest lists no hash_files
//!      = sha256("tree:h1:h2...")                otherwise, h_i = sha256 of each hash_files entry, in order
//! ```
//!
//! The kernel walks a folder on disk and hands the per-file digests to [`tree_hash_of_digests`];
//! the registry has the files in memory and calls [`tree_hash`]. Both end in the same function.

use crate::{sha256_hex, Files, Refusal, Result};
use sha2::{Digest, Sha256};

/// Files and folders the fingerprint ignores (caches an interpreter or the OS leaves behind).
pub fn skipped(rel: &str) -> bool {
    rel.split('/').any(|p| p == "__pycache__" || p == ".DS_Store") || rel.ends_with(".pyc")
}

/// The tree hash from `(relative path, hex sha256 of the file)` pairs. Skipped paths are dropped;
/// order does not matter (the paths are sorted here).
pub fn tree_hash_of_digests<I, P, D>(entries: I) -> String
where
    I: IntoIterator<Item = (P, D)>,
    P: Into<String>,
    D: Into<String>,
{
    let mut v: Vec<(String, String)> = entries.into_iter().map(|(p, d)| (p.into(), d.into())).filter(|(p, _)| !skipped(p)).collect();
    v.sort();
    let mut h = Sha256::new();
    for (rel, digest) in v {
        h.update(rel.as_bytes());
        h.update([0]);
        h.update(digest.as_bytes());
        h.update([0]);
    }
    crate::hex(&h.finalize())
}

/// The tree hash of files held in memory.
pub fn tree_hash(files: &Files) -> String {
    tree_hash_of_digests(files.iter().map(|(rel, bytes)| (rel.clone(), sha256_hex(bytes))))
}

/// The tree hash combined with the digests of the manifest's `hash_files`, in manifest order.
pub fn combine(tree: String, hash_file_digests: &[String]) -> String {
    if hash_file_digests.is_empty() {
        return tree;
    }
    let mut parts = vec![tree];
    parts.extend(hash_file_digests.iter().cloned());
    sha256_hex(parts.join(":").as_bytes())
}

/// Where a `hash_files` entry points, for a package held in memory.
pub const SHARED_LIB_PREFIX: &str = "{dir}/../_lib/";

/// The kernel's `Instrument::hash` for a package in memory. `shared_lib` maps a file of the shared
/// library (`instruments/_lib/`) to its bytes; `hash_files` may name only those or files inside
/// the package.
///
/// For a package built from Rust source (see [`crate::cargo`]) this is the *source* fingerprint:
/// build outputs (`bin/`, `target/`) are left out of the tree, and `hash_files` entries naming a
/// program the build makes (`{dir}/bin/<program>`) are skipped. The kernel's own hash adds the
/// built program's digest on the machine that built it ([`with_built`]).
pub fn instrument_hash(files: &Files, manifest: &serde_json::Value, shared_lib: &Files) -> Result<String> {
    instrument_hash_digested(&digests_of(files), manifest, &digests_of(shared_lib))
}

/// Each file's hex SHA-256.
pub fn digests_of(files: &Files) -> Digests {
    files.iter().map(|(k, v)| (k.clone(), sha256_hex(v))).collect()
}

/// Relative path → hex SHA-256 of the file.
pub type Digests = std::collections::BTreeMap<String, String>;

/// [`instrument_hash`] from per-file digests already computed (a Worker hashes with the platform's
/// own SHA-256, far faster than WebAssembly). The same result for the same files.
pub fn instrument_hash_digested(files: &Digests, manifest: &serde_json::Value, shared_lib: &Digests) -> Result<String> {
    let source = files.contains_key("Cargo.toml");
    let kept: Vec<(&String, &String)> = files.iter().filter(|(rel, _)| !(source && crate::cargo::built_output(rel))).collect();
    let mut digests = vec![];
    for entry in manifest["hash_files"].as_array().into_iter().flatten() {
        let entry = entry.as_str().ok_or_else(|| Refusal::new("hash_files must be a list of strings"))?;
        if source && crate::cargo::built_program(entry).is_some() {
            continue;
        }
        digests.push(hash_file_digest(entry, files, shared_lib)?);
    }
    Ok(combine(tree_hash_of_digests(kept.into_iter().map(|(k, v)| (k.clone(), v.clone()))), &digests))
}

/// The kernel's local fingerprint of a package built from source: its source fingerprint with the
/// digests of the programs the build made, in `hash_files` order. Admission is tied to this, so a
/// different program revokes it; the registry and volunteers compare the source fingerprint.
pub fn with_built(source_hash: String, built_digests: &[String]) -> String {
    if built_digests.is_empty() {
        return source_hash;
    }
    let mut parts = vec![format!("source:{source_hash}")];
    parts.extend(built_digests.iter().cloned());
    sha256_hex(parts.join(":").as_bytes())
}

fn hash_file_digest(entry: &str, files: &Digests, shared_lib: &Digests) -> Result<String> {
    if let Some(lib) = entry.strip_prefix(SHARED_LIB_PREFIX) {
        return shared_lib.get(lib).cloned().ok_or_else(|| {
            let have: Vec<&str> = shared_lib.keys().map(|s| s.as_str()).collect();
            Refusal::new(format!("hash_files names {entry}, which is not in Invntr's shared library"))
                .hint(format!("the shared library has: {}", if have.is_empty() { "nothing".into() } else { have.join(", ") }))
        });
    }
    if let Some(rel) = entry.strip_prefix("{dir}/") {
        if let Some(d) = files.get(rel) {
            return Ok(d.clone());
        }
    }
    Err(Refusal::new(format!("hash_files entry {entry:?} is outside the package"))
        .hint("only files inside the instrument folder ({dir}/...) or the shared library ({dir}/../_lib/...) can be fingerprinted"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter().map(|(p, b)| (p.to_string(), b.as_bytes().to_vec())).collect()
    }

    #[test]
    fn same_algorithm_as_the_kernel_and_the_python_registry() {
        // A fixed vector (kept since the first registry prototype): a.py = "1", b.py = "2", a cache file skipped.
        let f = files(&[("b.py", "2"), ("a.py", "1"), ("__pycache__/x.pyc", "junk")]);
        let mut h = Sha256::new();
        for (rel, body) in [("a.py", "1"), ("b.py", "2")] {
            h.update(rel.as_bytes());
            h.update([0]);
            h.update(sha256_hex(body.as_bytes()).as_bytes());
            h.update([0]);
        }
        assert_eq!(tree_hash(&f), crate::hex(&h.finalize()));
        assert_eq!(tree_hash(&f), tree_hash_of_digests([("a.py", sha256_hex(b"1")), ("b.py", sha256_hex(b"2"))]));
    }

    #[test]
    fn hash_files_combine_in_manifest_order() {
        let f = files(&[("instrument.json", "{}"), ("run.py", "print(1)")]);
        let lib = files(&[("bench_scene.py", "scene")]);
        let m = serde_json::json!({"hash_files": ["{dir}/run.py", "{dir}/../_lib/bench_scene.py"]});
        let want = sha256_hex(format!("{}:{}:{}", tree_hash(&f), sha256_hex(b"print(1)"), sha256_hex(b"scene")).as_bytes());
        assert_eq!(instrument_hash(&f, &m, &lib).unwrap(), want);
        assert_eq!(instrument_hash(&f, &serde_json::json!({}), &lib).unwrap(), tree_hash(&f));
    }

    #[test]
    fn hash_files_outside_the_package_are_refused() {
        let f = files(&[("instrument.json", "{}")]);
        let m = serde_json::json!({"hash_files": ["{bench_bin}/bench-beam"]});
        assert!(instrument_hash(&f, &m, &Files::new()).unwrap_err().error.contains("outside the package"));
        let m = serde_json::json!({"hash_files": ["{dir}/../_lib/missing.py"]});
        assert!(instrument_hash(&f, &m, &Files::new()).unwrap_err().error.contains("shared library"));
    }

    #[test]
    fn a_source_package_is_fingerprinted_without_what_its_build_makes() {
        let src = files(&[("instrument.json", "{}"), ("Cargo.toml", "[package]"), ("src/main.rs", "fn main() {}")]);
        let m = serde_json::json!({"hash_files": ["{dir}/bin/bench-x"]});
        let h = instrument_hash(&src, &m, &Files::new()).unwrap();
        assert_eq!(h, tree_hash(&src));
        let mut built = src.clone();
        built.insert("bin/bench-x".into(), b"program".to_vec());
        built.insert("target/release/bench-x".into(), b"program".to_vec());
        assert_eq!(instrument_hash(&built, &m, &Files::new()).unwrap(), h, "author folder, archive and installed folder agree");
        assert_ne!(with_built(h.clone(), &[sha256_hex(b"program")]), with_built(h.clone(), &[sha256_hex(b"other")]));
        assert_eq!(with_built(h.clone(), &[]), h);
    }
}
