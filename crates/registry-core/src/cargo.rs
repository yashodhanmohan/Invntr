//! Instruments built from Rust source: what such a package may hold, and what its build makes.
//!
//! A package with a `Cargo.toml` at the top is built on the machine that runs it, inside the
//! sandbox: libraries come from crates.io at the exact versions and checksums its `Cargo.lock`
//! names (`cargo fetch --locked`), then the build runs with no network (`cargo build --frozen
//! --offline`). So the rules here make sure nothing in the package can change *what* is
//! downloaded or *how* it is built:
//!
//! - a `Cargo.lock` is required, and every library in it comes from crates.io with a checksum;
//! - no `[patch]`, `[replace]`, git or other-registry dependencies;
//! - no `path` that leads outside the package;
//! - no `.cargo/` configuration and no `rust-toolchain` file.
//!
//! What a build makes (`bin/`, `target/`) is never part of the package or of its fingerprint.
//! The fingerprint covers the source; the kernel adds the built program's own hash on the
//! machine that built it, so a swapped program still revokes admission there.

use crate::{Files, Refusal, Result};

/// The one place libraries may come from.
pub const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// A package with a `Cargo.toml` at the top is built from Rust source.
pub fn is_source_package(files: &Files) -> bool {
    files.contains_key("Cargo.toml")
}

/// What a build makes, never part of a source package or its fingerprint.
pub fn built_output(rel: &str) -> bool {
    matches!(rel.split('/').next(), Some("bin") | Some("target"))
}

/// The program a `hash_files` or `command` entry names, when it is one the build makes:
/// `{dir}/bin/<program>`.
pub fn built_program(entry: &str) -> Option<&str> {
    entry.strip_prefix("{dir}/bin/").filter(|p| !p.is_empty() && !p.contains('/') && *p != "." && *p != "..")
}

/// The files of a source package as they are shipped and fingerprinted: without built outputs.
/// Packages without a `Cargo.toml` are returned whole.
pub fn source_only(files: &Files) -> Files {
    if !is_source_package(files) {
        return files.clone();
    }
    files.iter().filter(|(rel, _)| !built_output(rel)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Check a source package against the build rules.
pub fn check(files: &Files) -> Result<()> {
    for rel in files.keys() {
        let parts: Vec<&str> = rel.split('/').collect();
        if parts.iter().any(|p| *p == ".cargo") {
            return Err(Refusal::new(format!("{rel}: a package cannot carry cargo configuration"))
                .hint("cargo configuration can change where libraries come from and how the build runs; remove .cargo/"));
        }
        if parts.last().is_some_and(|f| f.starts_with("rust-toolchain")) {
            return Err(Refusal::new(format!("{rel}: a package cannot choose the Rust toolchain"))
                .hint("the machine that builds it uses its own installed Rust; remove the rust-toolchain file"));
        }
        if built_output(rel) {
            return Err(Refusal::new(format!("{rel}: the package carries build output")).hint("remove bin/ and target/; they are made by the build"));
        }
    }
    let lock = files.get("Cargo.lock").ok_or_else(|| {
        Refusal::new("the package has a Cargo.toml but no Cargo.lock").hint("ship the Cargo.lock so every machine builds against the same library versions")
    })?;
    check_lock(&String::from_utf8_lossy(lock))?;
    for (rel, body) in files {
        if rel == "Cargo.toml" || rel.ends_with("/Cargo.toml") {
            check_manifest(rel, &String::from_utf8_lossy(body))?;
        }
    }
    Ok(())
}

/// Every library in the lock file comes from crates.io and carries a checksum.
pub fn check_lock(text: &str) -> Result<()> {
    for block in text.split("[[package]]").skip(1) {
        let name = field(block, "name").unwrap_or("?");
        match field(block, "source") {
            None => {} // a crate inside the package (a path dependency): its source is in the package
            Some(CRATES_IO) => {
                if field(block, "checksum").is_none() {
                    return Err(Refusal::new(format!("Cargo.lock: {name} has no checksum")).hint("regenerate the lock file with a current cargo"));
                }
            }
            Some(other) => {
                return Err(Refusal::new(format!("Cargo.lock: {name} comes from {other}, not crates.io"))
                    .hint("libraries may come only from crates.io, where anyone can read them"));
            }
        }
    }
    Ok(())
}

/// The `key = "value"` of a lock-file block.
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"'))
    })
}

/// True when a Rust source package pins `libm` or `portable-math` in its `Cargo.lock`.
pub fn has_portable_math(files: &Files) -> bool {
    let Some(lock) = files.get("Cargo.lock") else { return false };
    let text = String::from_utf8_lossy(lock);
    text.split("[[package]]")
        .skip(1)
        .filter_map(|b| field(b, "name"))
        .any(|n| n == "libm" || n == "portable-math" || n == "bench-portable-math")
}

/// True when an SPDX or free-form licence string names a copyleft or non-commercial licence
/// incompatible with Invntr's permissive MIT / Apache-2.0 registry policy.
pub fn is_copyleft_or_restricted(lic: &str) -> bool {
    let up = lic.to_ascii_uppercase();
    ["GPL", "AGPL", "LGPL", "SSPL", "CC-BY-NC", "NON-COMMERCIAL", "NONCOMMERCIAL", "PROPRIETARY"]
        .iter()
        .any(|tok| up.contains(tok))
}

fn check_manifest(rel: &str, text: &str) -> Result<()> {
    let dir: Vec<&str> = rel.rsplit_once('/').map(|(d, _)| d.split('/').collect()).unwrap_or_default();
    for (n, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        let at = || format!("{rel}:{}", n + 1);
        if line.starts_with("[patch") || line.starts_with("[replace") {
            return Err(Refusal::new(format!("{}: {line} swaps libraries for other code", at())).hint("remove it; libraries come from crates.io as Cargo.lock names them"));
        }
        for key in ["git", "registry", "registry-index"] {
            if has_key(line, key) {
                return Err(Refusal::new(format!("{}: a {key} dependency", at())).hint("libraries may come only from crates.io; put local code inside the package and use path"));
            }
        }
        for lic in values_of(line, "license") {
            if is_copyleft_or_restricted(lic) {
                return Err(Refusal::new(format!("{}: licence {lic:?} is copyleft or restricted", at()))
                    .hint("Invntr registry packages must be permissively licensed (e.g. MIT, Apache-2.0, BSD-3-Clause, CC0-1.0)"));
            }
        }
        for p in values_of(line, "path") {
            if !inside(&dir, p) {
                return Err(Refusal::new(format!("{}: path {p:?} leads outside the package", at())).hint("everything the build reads must be inside the package"));
            }
        }
    }
    Ok(())
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

/// `key =` as a key (at the start of the line or inside an inline table), not inside a string.
fn has_key(line: &str, key: &str) -> bool {
    !key_positions(line, key).is_empty()
}

/// The quoted values of `key = "..."` on a line.
fn values_of<'a>(line: &'a str, key: &str) -> Vec<&'a str> {
    key_positions(line, key)
        .into_iter()
        .filter_map(|after_eq| {
            let rest = line[after_eq..].trim_start();
            let rest = rest.strip_prefix('"')?;
            rest.find('"').map(|end| &rest[..end])
        })
        .collect()
}

/// Byte offsets just past `key =` for each place `key` is used as a TOML key on the line.
fn key_positions(line: &str, key: &str) -> Vec<usize> {
    let b = line.as_bytes();
    let mut out = vec![];
    let mut in_str = false;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            in_str = !in_str;
            i += 1;
            continue;
        }
        if !in_str && line[i..].starts_with(key) {
            let before_ok = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'{' | b',');
            let mut j = i + key.len();
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            if before_ok && j < b.len() && b[j] == b'=' && b.get(j + 1) != Some(&b'=') {
                out.push(j + 1);
            }
        }
        i += 1;
    }
    out
}

/// Whether `path`, relative to the folder `dir` (parts from the package top), stays inside the package.
fn inside(dir: &[&str], path: &str) -> bool {
    if path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return false;
    }
    let mut at: Vec<&str> = dir.to_vec();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if at.pop().is_none() {
                    return false;
                }
            }
            p => at.push(p),
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "version = 4\n\n[[package]]\nname = \"pkg\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"ab\"\n";

    fn pkg(extra: &[(&str, &str)]) -> Files {
        let mut f: Files = [("Cargo.toml", "[package]\nname = \"pkg\"\n[dependencies]\nlib = { path = \"deps/lib\" }\n"), ("Cargo.lock", LOCK), ("deps/lib/Cargo.toml", "[dependencies]\nsib = { path = \"../sib\" }\n")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
            .collect();
        for (k, v) in extra {
            f.insert(k.to_string(), v.as_bytes().to_vec());
        }
        f
    }

    fn refused(f: &Files) -> String {
        check(f).unwrap_err().error
    }

    #[test]
    fn a_clean_package_passes() {
        check(&pkg(&[])).unwrap();
    }

    #[test]
    fn nothing_may_change_what_is_downloaded_or_how_it_builds() {
        assert!(refused(&pkg(&[(".cargo/config.toml", "")])).contains("cargo configuration"));
        assert!(refused(&pkg(&[("rust-toolchain.toml", "")])).contains("toolchain"));
        assert!(refused(&pkg(&[("target/release/x", "")])).contains("build output"));
        let mut f = pkg(&[]);
        f.remove("Cargo.lock");
        assert!(refused(&f).contains("no Cargo.lock"));
        let f = pkg(&[("Cargo.lock", "[[package]]\nname = \"evil\"\nsource = \"git+https://example.com/evil\"\n")]);
        assert!(refused(&f).contains("not crates.io"));
        let f = pkg(&[("Cargo.lock", "[[package]]\nname = \"serde\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n")]);
        assert!(refused(&f).contains("no checksum"));
        let f = pkg(&[("Cargo.toml", "[patch.crates-io]\nserde = { path = \"x\" }\n")]);
        assert!(refused(&f).contains("swaps libraries"));
        let f = pkg(&[("Cargo.toml", "[dependencies]\nx = { git = \"https://example.com/x\" }\n")]);
        assert!(refused(&f).contains("git dependency"));
        let f = pkg(&[("deps/lib/Cargo.toml", "[dependencies]\nx = { path = \"../../../outside\" }\n")]);
        assert!(refused(&f).contains("outside the package"));
        let f = pkg(&[("Cargo.toml", "[dependencies]\nx = { path = \"/etc\" }\n")]);
        assert!(refused(&f).contains("outside the package"));
    }

    #[test]
    fn keys_inside_strings_and_comments_do_not_count() {
        check(&pkg(&[("Cargo.toml", "[package]\ndescription = \"uses git = and path = words\" # git = \"x\"\n")])).unwrap();
    }

    #[test]
    fn built_programs_and_outputs() {
        assert_eq!(built_program("{dir}/bin/bench-beam"), Some("bench-beam"));
        assert_eq!(built_program("{dir}/bin/a/b"), None);
        assert_eq!(built_program("{dir}/run.py"), None);
        let f = pkg(&[("bin/bench-beam", "x"), ("target/x", "y")]);
        let s = source_only(&f);
        assert!(!s.contains_key("bin/bench-beam") && !s.contains_key("target/x") && s.contains_key("Cargo.toml"));
    }

    #[test]
    fn rejects_copyleft_license_and_detects_portable_math() {
        for bad in ["GPL-2.0-only", "GPL-3.0-or-later", "AGPL-3.0-only", "LGPL-2.1", "SSPL-1.0"] {
            let f = pkg(&[("Cargo.toml", &format!("[package]\nname = \"pkg\"\nlicense = \"{bad}\"\n"))]);
            assert!(refused(&f).contains("copyleft"), "expected refusal for {bad}");
        }
        for ok in ["MIT", "Apache-2.0", "MIT OR Apache-2.0", "BSD-3-Clause"] {
            let f = pkg(&[("Cargo.toml", &format!("[package]\nname = \"pkg\"\nlicense = \"{ok}\"\n"))]);
            check(&f).unwrap();
        }
        assert!(!has_portable_math(&pkg(&[])));
        let with_libm = pkg(&[("Cargo.lock", "[[package]]\nname = \"libm\"\nversion = \"0.2.15\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"ab\"\n")]);
        assert!(has_portable_math(&with_libm));
        let with_pm = pkg(&[("Cargo.lock", "[[package]]\nname = \"portable-math\"\nversion = \"0.1.0\"\n")]);
        assert!(has_portable_math(&with_pm));
    }
}
