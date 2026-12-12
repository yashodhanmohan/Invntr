//! The registry's package rules, and the searchable description of an instrument.
//!
//! **Source only.** A package carries the code that runs, never a ready-made program: anyone can
//! read every line before running it. So the rules refuse executables and libraries (recognised by
//! their first bytes, whatever their names), anything under `bin/`, and `{bench_bin}` (a program
//! from outside the package). A compiled instrument ships its Rust source (`Cargo.toml`) and is
//! built from it; its `command` names the program that build makes.
//!
//! [`safety_flags`] reads the code for things a reviewer should look at (network, launching
//! programs, running code from strings). Flags inform; the sandbox is what stops them.

use crate::{Files, Refusal, Result};
use serde_json::{json, Value};

pub const SCRIPT_RUNNERS: &[&str] = &["python3", "python", "uv"];

/// Check a package against the rules. Returns its manifest.
pub fn check(name: &str, files: &Files) -> Result<Value> {
    let raw = files.get("instrument.json").ok_or_else(|| Refusal::new("instrument.json is missing at the top of the instrument folder"))?;
    let m: Value = serde_json::from_slice(raw).map_err(|e| Refusal::new(format!("instrument.json is not JSON: {e}")))?;
    if !m.is_object() {
        return Err(Refusal::new("instrument.json must be an object"));
    }
    if m["name"].as_str() != Some(name) {
        return Err(Refusal::new(format!("the folder is {name:?} but instrument.json says name {}", m["name"])).hint("they must match"));
    }
    if !valid_name(name) {
        return Err(Refusal::new(format!("name {name:?}: use 2-48 characters, lower case letters, digits and _, starting with a letter")));
    }
    crate::agreement::check(&m)?;
    let version = m["version"].as_str().unwrap_or("");
    if parse_version(version).is_none() {
        return Err(Refusal::new(format!("version {:?}: use MAJOR.MINOR.PATCH, e.g. 0.1.0", m["version"])));
    }
    if m["summary"].as_str().unwrap_or("").trim().is_empty() {
        return Err(Refusal::new("summary is empty").hint("say in one paragraph what the instrument computes and how it is checked"));
    }

    // Source only + permissive licence gate.
    if let Some(lic) = m["license"].as_str() {
        if crate::cargo::is_copyleft_or_restricted(lic) {
            return Err(Refusal::new(format!("instrument.json: licence {lic:?} is copyleft or restricted"))
                .hint("Invntr registry packages must be permissively licensed (MIT, Apache-2.0, BSD-3-Clause, CC0-1.0)"));
        }
    }
    for (rel, body) in files {
        if rel == "bin" || rel.starts_with("bin/") {
            return Err(Refusal::new(format!("{rel}: the package carries a ready-made program"))
                .hint("packages are source only; ship the source and let it be built (compiled instruments: include Cargo.toml)"));
        }
        if let Some(kind) = executable_kind(rel, body) {
            return Err(Refusal::new(format!("{rel} is {kind}; packages are source only"))
                .hint("anyone must be able to read every line that runs: ship the source instead"));
        }
        if !rel.ends_with(".md") {
            let text = String::from_utf8_lossy(body);
            let up = text.to_ascii_uppercase();
            if up.contains("GNU GENERAL PUBLIC LICENSE")
                || up.contains("GNU AFFERO GENERAL PUBLIC LICENSE")
                || up.contains("SPDX-LICENSE-IDENTIFIER: GPL")
                || up.contains("SPDX-LICENSE-IDENTIFIER: AGPL")
                || up.contains("SPDX-LICENSE-IDENTIFIER: LGPL")
            {
                return Err(Refusal::new(format!("{rel}: contains a copyleft (GPL/AGPL/LGPL) licence header"))
                    .hint("remove copyleft files or replace third-party data tables with permissively licensed / clean-room equivalents"));
            }
        }
    }

    let cmd: Vec<&str> = m["command"].as_array().and_then(|a| a.iter().map(|c| c.as_str()).collect()).unwrap_or_default();
    if cmd.is_empty() {
        return Err(Refusal::new("command must be a list of strings, e.g. [\"python3\", \"{dir}/run.py\"]"));
    }
    if cmd.iter().any(|c| c.contains("{bench_bin}")) {
        return Err(Refusal::new("the command uses {bench_bin}, a program from outside the package")
            .hint("a registry package must carry everything it runs, as source"));
    }
    let native = cmd[0].starts_with("{dir}/") && !cmd[0].starts_with("{dir}/../");
    if native {
        if !files.contains_key("Cargo.toml") {
            return Err(Refusal::new(format!("the command runs {}, a compiled program, but the package has no Cargo.toml", cmd[0]))
                .hint("ship the Rust source with its Cargo.toml; the program is built from it"));
        }
        if crate::cargo::built_program(cmd[0]).is_none() {
            return Err(Refusal::new(format!("the command runs {}; a program built from the package must be {{dir}}/bin/<program>", cmd[0])));
        }
    } else if !SCRIPT_RUNNERS.contains(&cmd[0]) {
        return Err(Refusal::new(format!("command starts with {:?}; use a script runner ({}) or a program built from the package's own source", cmd[0], SCRIPT_RUNNERS.join(", "))));
    }
    // One definition everywhere: a Cargo.toml at the top makes it a source package (the kernel
    // and the fingerprint leave bin/ and target/ out), so the build rules apply whatever it runs.
    if crate::cargo::is_source_package(files) {
        crate::cargo::check(files)?;
    }
    for c in &cmd[1..] {
        if let Some(rel) = c.strip_prefix("{dir}/") {
            if !rel.starts_with("../") && !files.contains_key(rel) {
                return Err(Refusal::new(format!("command names {c}, which is not in the package")));
            }
        }
    }

    // Outside programs wait for their own rule (declared, checked dependencies); until then a
    // package may not launch one.
    if let Some(f) = safety_flags(files).into_iter().find(|f| f["what"] == "launches other programs") {
        return Err(Refusal::new(format!("{}:{} launches another program: {}", f["file"].as_str().unwrap_or(""), f["line"], f["text"].as_str().unwrap_or("")))
            .hint("instruments that need outside programs are not accepted yet; their rule (declared and checked dependencies) is being designed"));
    }
    // Math people read must be math the surfaces can show: every $…$ inside Invntr's subset.
    let mut prose: Vec<(String, &str)> = vec![("summary".into(), m["summary"].as_str().unwrap_or(""))];
    for (k, p) in m["inputs"]["properties"].as_object().into_iter().flatten() {
        prose.push((format!("inputs.{k}.description"), p["description"].as_str().unwrap_or("")));
    }
    for (k, c) in m["selftest"].as_array().into_iter().flatten().enumerate() {
        prose.push((format!("selftest case {}", k + 1), c["name"].as_str().unwrap_or("")));
    }
    for (k, o) in m["outputs"].as_object().into_iter().flatten() {
        prose.push((format!("outputs.{k}.description"), o["description"].as_str().unwrap_or("")));
    }
    for (field, text) in prose {
        if let Err(e) = crate::typeset::check(text) {
            return Err(Refusal::new(format!("{field}: {e}")).hint("math goes between $…$ in Invntr's TeX subset (fractions, scripts, roots, sums, Greek, matrices); write a dollar sign as \\$"));
        }
    }
    if !(m.get("inputs").is_none() || m["inputs"].is_object()) {
        return Err(Refusal::new("inputs must be a JSON schema object"));
    }
    let cases = m["selftest"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| {
        Refusal::new("selftest is missing or empty").hint("list known-answer cases: {name, inputs, expect: {reading: {value, rel_tol} | {min, max} | {equals}}}, or {name, inputs, expect_refusal: \"the reason it must give\"} for inputs it must refuse")
    })?;
    // Readings or a refusal, and at least one case with readings (crate::cases).
    crate::cases::check(cases, &|k, _| format!("selftest case {}", k + 1))?;
    for (k, case) in cases.iter().enumerate() {
        if case["name"].as_str().unwrap_or("").trim().is_empty() {
            return Err(Refusal::new(format!("selftest case {} has no name", k + 1)).hint("name it after its known answer and where that answer comes from"));
        }
    }
    if let Some(h) = m.get("hash_files") {
        if !h.as_array().is_some_and(|a| a.iter().all(|x| x.is_string())) {
            return Err(Refusal::new("hash_files must be a list of strings"));
        }
    }
    if let Some(tier) = m.get("runtime_tier") {
        let t = tier.as_str().unwrap_or("");
        if !matches!(t, "tier0" | "tier1" | "tier2") {
            return Err(Refusal::new("runtime_tier must be one of: tier0, tier1, tier2"));
        }
        if t == "tier1" {
            let img = m["solver"]["image"].as_str().unwrap_or("");
            if !img.contains("@sha256:") {
                return Err(Refusal::new("tier1 (oci-solver) requires solver.image pinned by @sha256 digest")
                    .hint("pin an immutable OCI digest, e.g. \"solver\": {\"image\": \"ghcr.io/org/ngspice@sha256:...\"}"));
            }
        }
    }
    if let Some(dc) = m.get("determinism_class") {
        let d = dc.as_str().unwrap_or("");
        if !matches!(d, "cross-arch-exact" | "container-pinned" | "local-unverified") {
            return Err(Refusal::new("determinism_class must be one of: cross-arch-exact, container-pinned, local-unverified"));
        }
    }
    Ok(m)
}

/// `name` as the registry allows it: 2-48 of `a-z0-9_`, starting with a letter.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    (2..=48).contains(&b.len()) && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// `MAJOR.MINOR.PATCH` as numbers, for ordering versions.
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.split('.');
    let p = |s: Option<&str>| s.filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())).and_then(|s| s.parse().ok());
    let out = (p(it.next())?, p(it.next())?, p(it.next())?);
    it.next().is_none().then_some(out)
}

/// What kind of ready-made program a file is, from its first bytes or its name. Compiled Python
/// (any spelling) and zip archives (by name, or by the zip directory a reader finds at the end of
/// the file, which is how Python's `zipimport` finds one) count too: a program can import code from
/// either, and a reviewer cannot read it (issue #42).
pub fn executable_kind(rel: &str, body: &[u8]) -> Option<&'static str> {
    if crate::fingerprint::compiled_python(rel) {
        return Some("compiled Python");
    }
    let zip_name = [".zip", ".pyz", ".whl", ".egg", ".jar"].iter().any(|e| rel.to_ascii_lowercase().ends_with(e));
    if zip_name || body.starts_with(b"PK\x03\x04") || body[body.len().saturating_sub(65_557)..].windows(4).any(|w| w == b"PK\x05\x06") {
        return Some("a zip archive (a program can import code from one)");
    }
    let magic: &[(&[u8], &str)] = &[
        (b"\x7fELF", "a Linux program (ELF)"),
        (b"\xcf\xfa\xed\xfe", "a macOS program (Mach-O)"),
        (b"\xce\xfa\xed\xfe", "a macOS program (Mach-O)"),
        (b"\xfe\xed\xfa\xcf", "a macOS program (Mach-O)"),
        (b"\xfe\xed\xfa\xce", "a macOS program (Mach-O)"),
        (b"\xca\xfe\xba\xbe", "a compiled program (universal binary or Java class)"),
        (b"MZ", "a Windows program (PE)"),
        (b"\0asm", "a WebAssembly module"),
        (b"!<arch>\n", "a compiled library archive"),
    ];
    for (m, kind) in magic {
        if body.starts_with(m) {
            return Some(kind);
        }
    }
    let lower = rel.to_ascii_lowercase();
    for ext in [".so", ".dylib", ".dll", ".exe", ".a", ".o", ".lib", ".wasm", ".jar", ".whl", ".egg", ".zip", ".pyz", ".pyd"] {
        if lower.ends_with(ext) {
            return Some("a compiled file");
        }
    }
    None
}

/// Things in the code a reviewer should look at. Each flag: `{file, line, what, text}`.
///
/// Each pattern belongs to the languages it means something in: `eval(` runs a string in Python and
/// is an ordinary method name in Rust. Comments are left out (`#` in Python and shell, `//` in Rust).
/// A Rust file that defines symbols by their C names (`no_mangle`, `export_name`) gets one flag for
/// all of them, with `times`: such a symbol can stand in for a C library function, which is how this
/// repository's `portable-math` gives every machine the same `sin` and `pow`, and is also how a
/// package could change what another library's call does inside its own program.
pub fn safety_flags(files: &Files) -> Vec<Value> {
    const SCRIPT: &[&str] = &["py", "sh"];
    const RUST: &[&str] = &["rs"];
    const C_NAME: &str = "defines a symbol by its C name (it can stand in for a C library function)";
    const PATTERNS: &[(&str, &str, &[&str])] = &[
        ("import socket", "network access", SCRIPT),
        ("urllib", "network access", SCRIPT),
        ("import requests", "network access", SCRIPT),
        ("http.client", "network access", SCRIPT),
        ("httpx", "network access", SCRIPT),
        ("std::net", "network access", RUST),
        ("reqwest", "network access", RUST),
        ("subprocess", "launches other programs", SCRIPT),
        ("os.system", "launches other programs", SCRIPT),
        ("os.popen", "launches other programs", SCRIPT),
        ("Command::new", "launches other programs", RUST),
        ("eval(", "runs code from a string", SCRIPT),
        ("exec(", "runs code from a string", SCRIPT),
        ("__import__", "imports code by name at run time", SCRIPT),
        ("ctypes", "loads native code", SCRIPT),
        ("unsafe ", "uses unsafe Rust", RUST),
        ("no_mangle", C_NAME, RUST),
        ("export_name", C_NAME, RUST),
    ];
    let mut out: Vec<Value> = vec![];
    for (rel, body) in files {
        let Some(lang) = ["py", "rs", "sh"].into_iter().find(|x| rel.ends_with(&format!(".{x}"))) else { continue };
        let text = String::from_utf8_lossy(body);
        // Most files match nothing: one pass per pattern over the whole file before any line work.
        if !PATTERNS.iter().any(|(pat, _, langs)| langs.contains(&lang) && text.contains(pat)) {
            continue;
        }
        let comment = if lang == "rs" { "//" } else { "#" };
        let mut c_names: Option<usize> = None;
        for (n, line) in text.lines().enumerate() {
            let code = line.split(comment).next().unwrap_or("");
            for (pat, what, langs) in PATTERNS {
                if !langs.contains(&lang) || !code.contains(pat) {
                    continue;
                }
                if *what == C_NAME {
                    match c_names {
                        Some(at) => {
                            let times = out[at]["times"].as_u64().unwrap_or(1) + 1;
                            out[at]["times"] = json!(times);
                        }
                        None => {
                            c_names = Some(out.len());
                            out.push(json!({"file": rel, "line": n + 1, "what": what, "times": 1, "text": line.trim().chars().take(120).collect::<String>()}));
                        }
                    }
                    break;
                }
                out.push(json!({"file": rel, "line": n + 1, "what": what, "text": line.trim().chars().take(120).collect::<String>()}));
            }
        }
    }
    if crate::cargo::is_source_package(files) && !crate::cargo::has_portable_math(files) {
        out.push(json!({
            "file": "Cargo.lock",
            "line": 1,
            "what": "os-math-risk",
            "text": "Rust source package does not pin libm or portable-math; transcendental math may differ across macOS and Linux"
        }));
    }
    out
}

/// How the instrument runs: `python-uv`, `python`, or `native` (built from its own source).
pub fn runtime(m: &Value) -> &'static str {
    match m["command"][0].as_str().unwrap_or("") {
        c if c.starts_with("{dir}/") => "native",
        "uv" => "python-uv",
        _ => "python",
    }
}

/// The searchable record of a manifest, shared by the registry API and the site's instruments.json.
pub fn describe(m: &Value) -> Value {
    let inputs: Vec<Value> = m["inputs"]["properties"]
        .as_object()
        .map(|p| {
            p.iter()
                .map(|(k, v)| {
                    let ty = v["type"].clone();
                    let ty = if ty.is_null() && v.get("enum").is_some() { json!("enum") } else { ty };
                    let mut rec = json!({"name": k, "type": ty, "unit": v["unit"], "default": v["default"], "enum": v["enum"], "description": v["description"]});
                    if let Some(items) = v.get("items") {
                        rec["items"] = items.clone();
                    }
                    if let Some(nested) = v.get("properties") {
                        rec["properties"] = nested.clone();
                    }
                    rec
                })
                .collect()
        })
        .unwrap_or_default();
    let outputs: Vec<Value> = m["outputs"]
        .as_object()
        .map(|o| o.iter().map(|(k, v)| json!({"name": k, "unit": v["unit"], "description": v["description"]})).collect())
        .unwrap_or_default();
    let selftests: Vec<Value> = m["selftest"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| {
                    let mut checks: Vec<&String> = c["expect"].as_object().map(|e| e.keys().collect()).unwrap_or_default();
                    checks.sort();
                    let mut rec = json!({"name": c["name"], "checks": checks});
                    // A refusal case: the reason the instrument must give (shown as plain text).
                    if let Some(r) = crate::cases::expected_refusal(c) {
                        rec["refuses"] = json!(r);
                    }
                    rec
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "name": m["name"], "version": m["version"], "summary": m["summary"], "runtime": runtime(m),
        "timeout_s": m["timeout_s"], "estimate_s": m["estimate_s"],
        "inputs": inputs, "outputs": outputs, "selftests": selftests, "title": m["present"]["title"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(manifest: Value, extra: &[(&str, &[u8])]) -> Files {
        let mut f = Files::new();
        f.insert("instrument.json".into(), serde_json::to_vec(&manifest).unwrap());
        f.insert("run.py".into(), b"print(1)\n".to_vec());
        for (p, b) in extra {
            f.insert(p.to_string(), b.to_vec());
        }
        f
    }

    fn good() -> Value {
        json!({"name": "pendulum", "version": "0.1.0", "summary": "Period of a pendulum.", "command": ["python3", "{dir}/run.py"],
               "inputs": {"properties": {"length": {"type": "number", "unit": "m", "default": 1.0}}},
               "selftest": [{"name": "small swing: 2 pi sqrt(L/g)", "inputs": {"length": 1.0}, "expect": {"period": {"value": 2.006, "rel_tol": 1e-3}}}]})
    }

    #[test]
    fn a_script_instrument_passes() {
        assert_eq!(check("pendulum", &pkg(good(), &[])).unwrap()["version"], "0.1.0");
    }

    #[test]
    fn ready_made_programs_are_refused_whatever_their_names() {
        let e = check("pendulum", &pkg(good(), &[("helper.txt", b"\x7fELF\x02\x01")])).unwrap_err();
        assert!(e.error.contains("Linux program"), "{e}");
        let e = check("pendulum", &pkg(good(), &[("lib/fast.dylib", b"whatever")])).unwrap_err();
        assert!(e.error.contains("compiled file"), "{e}");
        let e = check("pendulum", &pkg(good(), &[("bin/run", b"#!/bin/sh\n")])).unwrap_err();
        assert!(e.error.contains("ready-made program"), "{e}");
    }

    /// Issue #42: compiled Python in any spelling and zip archives (by name, or by contents even
    /// with bytes in front, as `zipimport` reads them) cannot be in a package; a data file that
    /// merely mentions "PK" can.
    #[test]
    fn compiled_python_and_zips_are_refused() {
        let mut zip_with_prefix = b"#!/usr/bin/env python3\n".to_vec();
        zip_with_prefix.extend(b"PK\x03\x04 local entry ... PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
        let cases: Vec<(&str, &[u8], &str)> = vec![
            ("__PYCACHE__/helper.cpython-313.PYC", b"\x00", "compiled Python"),
            ("helper.PYC", b"\x00", "compiled Python"),
            ("lib.zip", b"anything", "zip archive"),
            ("lib.pyz", b"anything", "zip archive"),
            ("helper.whl", b"anything", "zip archive"),
            ("data/table.dat", b"PK\x03\x04rest", "zip archive"),
            ("data/run.dat", &zip_with_prefix, "zip archive"),
        ];
        for (rel, body, says) in cases {
            let e = check("pendulum", &pkg(good(), &[(rel, body)])).unwrap_err();
            assert!(e.error.contains(says), "{rel}: {e}");
        }
        check("pendulum", &pkg(good(), &[("data/notes.txt", b"the PK sign and nothing else")])).unwrap();
    }

    #[test]
    fn compiled_instruments_need_their_source() {
        let mut m = good();
        m["command"] = json!(["{dir}/bin/bench-pendulum"]);
        assert!(check("pendulum", &pkg(m.clone(), &[])).unwrap_err().error.contains("no Cargo.toml"));
        let src: &[(&str, &[u8])] = &[("Cargo.toml", b"[package]\nname = \"p\"\n"), ("src/main.rs", b"fn main() {}\n")];
        assert!(check("pendulum", &pkg(m.clone(), src)).unwrap_err().error.contains("no Cargo.lock"));
        let with_lock: Vec<(&str, &[u8])> = src.iter().cloned().chain([("Cargo.lock", &b"version = 4\n"[..])]).collect();
        assert!(check("pendulum", &pkg(m.clone(), &with_lock)).is_ok());
        let mut odd = m.clone();
        odd["command"] = json!(["{dir}/target/release/bench-pendulum"]);
        assert!(check("pendulum", &pkg(odd, &with_lock)).unwrap_err().error.contains("{dir}/bin/<program>"));
        let mut m = good();
        m["command"] = json!(["{bench_bin}/bench-beam"]);
        assert!(check("pendulum", &pkg(m, &[])).unwrap_err().error.contains("outside the package"));
    }

    #[test]
    fn a_script_package_with_a_cargo_toml_obeys_the_build_rules() {
        // Otherwise target/x.py would ship outside the fingerprint.
        let e = check("pendulum", &pkg(good(), &[("Cargo.toml", b"[package]\n"), ("Cargo.lock", b"version = 4\n"), ("target/x.py", b"print(1)\n")])).unwrap_err();
        assert!(e.error.contains("build output"), "{e}");
        let e = check("pendulum", &pkg(good(), &[("Cargo.toml", b"[package]\n")])).unwrap_err();
        assert!(e.error.contains("no Cargo.lock"), "{e}");
    }

    #[test]
    fn outside_programs_wait_for_their_rule() {
        let e = check("pendulum", &pkg(good(), &[("helper.py", b"import subprocess\nsubprocess.run(['ngspice'])\n")])).unwrap_err();
        assert!(e.error.contains("launches another program"), "{e}");
    }

    #[test]
    fn math_must_be_in_the_subset() {
        let mut m = good();
        m["summary"] = json!("A pendulum: $T = 2\\pi\\sqrt{L/g}$.");
        assert!(check("pendulum", &pkg(m.clone(), &[])).is_ok());
        m["summary"] = json!("A pendulum: $T = 2\\pi\\sqrt{L/g$.");
        let e = check("pendulum", &pkg(m.clone(), &[])).unwrap_err();
        assert!(e.error.starts_with("summary: in $"), "{e}");
        m["summary"] = json!("Costs $5 a run.");
        assert!(check("pendulum", &pkg(m, &[])).unwrap_err().error.contains("never closed"));
    }

    #[test]
    fn known_answers_are_required() {
        let mut m = good();
        m["selftest"] = json!([{"name": "runs", "inputs": {}}]);
        assert!(check("pendulum", &pkg(m, &[])).unwrap_err().error.contains("no expect"));
        let mut m = good();
        m["selftest"] = json!([]);
        assert!(check("pendulum", &pkg(m, &[])).unwrap_err().error.contains("selftest"));
    }

    #[test]
    fn names_and_versions() {
        assert!(valid_name("thin_film") && !valid_name("Thin") && !valid_name("x") && !valid_name("9lives"));
        assert_eq!(parse_version("1.10.2"), Some((1, 10, 2)));
        assert!(parse_version("1.2").is_none() && parse_version("1.2.3.4").is_none() && parse_version("1.x.3").is_none());
        let mut m = good();
        m["name"] = json!("other");
        let e = check("pendulum", &pkg(m, &[])).unwrap_err();
        assert!(e.error.contains("instrument.json says name") && e.hint.as_deref() == Some("they must match"), "{e}");
    }

    #[test]
    fn safety_flags_point_at_the_line() {
        let f = pkg(good(), &[("fetch.py", b"import json\nimport urllib.request  # get data\nx = 1 # subprocess in a comment\n")]);
        let flags = safety_flags(&f);
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0]["line"], 2);
        assert_eq!(flags[0]["what"], "network access");
    }

    #[test]
    fn safety_flags_know_the_language() {
        let f = pkg(good(), &[
            ("src/main.rs", b"fn eval(x: f64) -> f64 { x } // unsafe in a comment, Command::new too\nfn main() { let y = eval(1.0); unsafe { std::hint::unreachable_unchecked() } }\n"),
            ("deps/m/src/lib.rs", b"#[unsafe(no_mangle)]\npub extern \"C\" fn sin(x: f64) -> f64 { x }\n#[unsafe(no_mangle)]\npub extern \"C\" fn cos(x: f64) -> f64 { x }\n#[export_name = \"tan\"]\npub extern \"C\" fn t(x: f64) -> f64 { x }\n"),
        ]);
        let flags = safety_flags(&f);
        // A Rust method called eval is not Python's eval; the comment is not code.
        assert!(flags.iter().all(|x| x["what"] != "runs code from a string" && x["what"] != "launches other programs"), "{flags:?}");
        let unsafe_rust: Vec<_> = flags.iter().filter(|x| x["what"] == "uses unsafe Rust").collect();
        assert_eq!((unsafe_rust.len(), unsafe_rust[0]["file"].as_str(), unsafe_rust[0]["line"].as_u64()), (1, Some("src/main.rs"), Some(2)));
        // Three symbols defined by their C names: one flag for the file, counted.
        let c: Vec<_> = flags.iter().filter(|x| x["what"].as_str().is_some_and(|w| w.starts_with("defines a symbol"))).collect();
        assert_eq!((c.len(), c[0]["file"].as_str(), c[0]["line"].as_u64(), c[0]["times"].as_u64()), (1, Some("deps/m/src/lib.rs"), Some(1), Some(3)));
    }

    #[test]
    fn describe_has_the_search_record_shape() {
        let mut m = good();
        m["inputs"]["properties"]["sites"] = json!({
            "type": "array",
            "items": {"type": "object", "properties": {"species": {"type": "string"}}}
        });
        let d = describe(&m);
        assert_eq!(d["runtime"], "python");
        assert_eq!(d["inputs"][0]["unit"], "m");
        let sites = d["inputs"].as_array().unwrap().iter().find(|i| i["name"] == "sites").unwrap();
        assert_eq!(sites["items"]["properties"]["species"]["type"], "string");
        assert_eq!(d["selftests"][0]["checks"][0], "period");
        assert!(d["selftests"][0].get("refuses").is_none(), "a case with readings carries no refusal");
        let mut m2 = m.clone();
        m2["selftest"].as_array_mut().unwrap().push(json!({"name": "a negative length is refused", "inputs": {"length": -1.0}, "expect_refusal": "length must be positive"}));
        let d2 = describe(&m2);
        assert_eq!((d2["selftests"][1]["refuses"].as_str(), d2["selftests"][1]["checks"].as_array().map(|c| c.len())), (Some("length must be positive"), Some(0)));
    }

    #[test]
    fn rejects_copyleft_manifest_license_and_gpl_source_header() {
        let mut m = good();
        m["license"] = json!("GPL-2.0-only");
        assert!(check("pendulum", &pkg(m, &[])).unwrap_err().error.contains("copyleft"));

        let mut m_ok = good();
        m_ok["license"] = json!("MIT OR Apache-2.0");
        assert!(check("pendulum", &pkg(m_ok.clone(), &[])).is_ok());

        let gpl_file = pkg(m_ok.clone(), &[("data/table.dh", b"# Licensed under the GNU General Public License v2\n1.0\n")]);
        assert!(check("pendulum", &gpl_file).unwrap_err().error.contains("copyleft"));

        // Mentioning GPL in README.md is fine (e.g. stating we avoided GPL tables).
        let md_only = pkg(m_ok, &[("README.md", b"Clean-room replacement; no GNU General Public License files.\n")]);
        assert!(check("pendulum", &md_only).is_ok());
    }

    #[test]
    fn flags_rust_os_math_risk_when_missing_libm() {
        let no_libm = pkg(
            good(),
            &[
                ("Cargo.toml", b"[package]\nname = \"p\"\nversion = \"0.1.0\"\n"),
                ("Cargo.lock", b"version = 4\n[[package]]\nname = \"p\"\nversion = \"0.1.0\"\n"),
            ],
        );
        let flags = safety_flags(&no_libm);
        assert!(flags.iter().any(|x| x["what"] == "os-math-risk"), "{flags:?}");

        let with_libm = pkg(
            good(),
            &[
                ("Cargo.toml", b"[package]\nname = \"p\"\nversion = \"0.1.0\"\n"),
                ("Cargo.lock", b"version = 4\n[[package]]\nname = \"libm\"\nversion = \"0.2.15\"\n"),
            ],
        );
        let flags = safety_flags(&with_libm);
        assert!(flags.iter().all(|x| x["what"] != "os-math-risk"), "{flags:?}");
    }

    #[test]
    fn validates_runtime_tier_and_determinism_class() {
        let mut m = good();
        m["runtime_tier"] = json!("tier1");
        m["determinism_class"] = json!("container-pinned");
        assert!(check("pendulum", &pkg(m.clone(), &[])).unwrap_err().error.contains("@sha256"));

        m["solver"] = json!({"image": "ghcr.io/invntr/ngspice@sha256:0123456789abcdef"});
        assert!(check("pendulum", &pkg(m, &[])).is_ok());
    }
}
