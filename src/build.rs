//! `invntr build <name>`: build an instrument from its own Rust source, inside the sandbox.
//!
//! Two steps, each in its own sandbox:
//!
//! 1. **Fetch.** `cargo fetch --locked`: the libraries the package's `Cargo.lock` names, from
//!    crates.io only (the package rules refuse anything else), each checked against its checksum.
//!    Network is allowed; writes only to Invntr's own cargo cache and the build folder.
//! 2. **Build.** `cargo build --release --frozen --offline` on a copy of the source in a fresh
//!    folder. No network; writes only to that folder. Paths are remapped so the same source and
//!    the same Rust give the same program wherever it is built.
//!
//! The programs are then copied into the instrument's `bin/`. The kernel's fingerprint of a source
//! package includes their digests ([`crate::instrument::Instrument::hash`]), so admission is tied
//! to exactly the program built here; any other program revokes it.
//!
//! The build never uses the person's own cargo settings, cache, wrappers or toolchain overrides:
//! it runs with a cleared environment, its own `CARGO_HOME` and a throwaway `HOME`.

use crate::instrument::Instrument;
use anyhow::{bail, Context, Result};
use invntr_registry_core::{cargo, Files};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

/// Compiler flags every instrument is built with, so that two machines build the same arithmetic.
pub const SAME_MATHS: &str = "-C llvm-args=-disable-fp-call-folding";

fn shared_cache_enabled() -> bool {
    !crate::setting("BUILD_CACHE")
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "none"))
}

fn cache_key(rustc: &str) -> String {
    let mut h = Sha256::new();
    h.update(rustc.as_bytes());
    h.update(b"\n");
    h.update(SAME_MATHS.as_bytes());
    h.update(b"\n");
    h.update(std::env::consts::OS.as_bytes());
    h.update(b"-");
    h.update(std::env::consts::ARCH.as_bytes());
    format!("{:x}", h.finalize())[..16].to_string()
}

pub fn build(inst: &Instrument) -> Result<Value> {
    if !inst.is_source_package() {
        bail!("{} is not built from a package's source (no Cargo.toml in {}); the lab's own compiled instruments are built by sh packs/install.sh", inst.name, inst.dir.display());
    }
    let programs = inst.built_programs();
    if programs.is_empty() {
        bail!("{}: the command must run a program the build makes, {{dir}}/bin/<program>", inst.name);
    }
    let files = cargo::source_only(&read_tree(&inst.dir)?);
    cargo::check(&files).map_err(|e| anyhow::anyhow!("{} cannot be built: {e}", inst.name))?;

    let started = Instant::now();
    let home = invntr_home()?;
    let cache = cargo_home(&home)?;

    // Probe rustc first in a minimal ephemeral directory so the shared target cache is keyed by
    // the exact compiler version + portable-math flags + platform.
    let probe = std::env::temp_dir().join(format!("invntr-probe-{}-{}", inst.name, std::process::id()));
    let _ = fs::remove_dir_all(&probe);
    for d in ["home", "tmp"] {
        fs::create_dir_all(probe.join(d))?;
    }
    let probe = fs::canonicalize(&probe)?;
    let rustc = tool_version(&probe, &cache, "rustc");
    let _ = fs::remove_dir_all(&probe);
    let rustc = rustc?;

    let use_shared = shared_cache_enabled();
    let (_lock_guard, work, target_dir) = if use_shared {
        let root = home.join("build-cache").join(cache_key(&rustc));
        fs::create_dir_all(&root)?;
        let root = fs::canonicalize(&root)?;
        // Serialize concurrent builds sharing the same target cache and fixed `work/src` path.
        // Keeping `work/src` at a fixed path makes RUSTFLAGS (--remap-path-prefix) identical across
        // packages so Cargo reuses all compiled dependency artifacts (serde, syn, libm, etc.).
        let lock = OpenOptions::new().create(true).read(true).write(true).open(root.join(".lock"))?;
        lock.lock().context("locking shared build cache")?;
        let work = root.join("work");
        let target_dir = root.join("target");
        fs::create_dir_all(&target_dir)?;
        (Some(lock), work, fs::canonicalize(&target_dir)?)
    } else {
        let work = std::env::temp_dir().join(format!("invntr-build-{}-{}", inst.name, std::process::id()));
        let target_dir = work.join("target");
        (None, work, target_dir)
    };

    let _ = fs::remove_dir_all(&work);
    let src = work.join("src");
    for (rel, body) in &files {
        let p = src.join(rel);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(&p, body)?;
    }
    for d in ["home", "tmp"] {
        fs::create_dir_all(work.join(d))?;
    }
    fs::create_dir_all(&target_dir)?;
    let work = fs::canonicalize(&work)?;
    let target_dir = fs::canonicalize(&target_dir)?;
    let src = work.join("src");

    // Never allow a failed or partial build to pick up a stale binary from an earlier package.
    for p in &programs {
        let _ = fs::remove_file(target_dir.join("release").join(p));
    }

    let result = (|| -> Result<Value> {
        run_cargo(&work, &target_dir, &cache, true, &["fetch", "--locked"]).context("fetching the libraries Cargo.lock names")?;
        let mut args = vec!["build", "--release", "--frozen", "--offline"];
        for p in &programs {
            args.push("--bin");
            args.push(p);
        }
        run_cargo(&work, &target_dir, &cache, false, &args).context("building")?;
        let bin = inst.dir.join("bin");
        fs::create_dir_all(&bin)?;
        let expects_portable = cargo::has_portable_math(&files);
        let mut built = vec![];
        for p in &programs {
            let from = target_dir.join("release").join(p);
            if !from.is_file() {
                bail!("the build finished but made no program called {p}; the package's Cargo.toml must have a [[bin]] named {p}");
            }
            let staged = bin.join(format!(".{p}.partial"));
            fs::copy(&from, &staged)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
            }
            fs::rename(&staged, bin.join(p))?;
            let bin_path = bin.join(p);
            let os_math = scan_os_math(&bin_path);
            if expects_portable && !os_math.is_empty() {
                let _ = fs::remove_file(&bin_path);
                bail!(
                    "{p} pins libm/portable-math yet still imports OS math symbols ({}); replace std float calls (e.g. 10f64.powf(x)) with libm::* calls so macOS and Linux agree",
                    os_math.join(", ")
                );
            }
            let mut entry = json!({"program": p, "sha256": crate::lab::sha256_file(&bin_path)?});
            if !os_math.is_empty() {
                entry["os_math_symbols"] = json!(os_math);
            }
            built.push(entry);
        }
        let _ = src;
        Ok(json!({
            "built": inst.name, "programs": built, "rustc": rustc, "sandbox": mode(),
            "cache": if use_shared { "shared" } else { "ephemeral" },
            "source_hash": inst.source_hash()?, "seconds": (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        }))
    })();
    if crate::setting("KEEP_BUILD").is_none() {
        let _ = fs::remove_dir_all(&work);
    }
    result
}

fn invntr_home() -> Result<PathBuf> {
    let home = crate::setting("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".invntr"));
    fs::create_dir_all(&home)?;
    Ok(fs::canonicalize(&home)?)
}

/// Invntr's own cargo cache: `$INVNTR_HOME/cargo` (default `~/.invntr/cargo`). Libraries in it are
/// checked against Cargo.lock's checksums on every build, so sharing it between packages is safe.
fn cargo_home(home: &Path) -> Result<PathBuf> {
    let c = home.join("cargo");
    fs::create_dir_all(&c)?;
    Ok(fs::canonicalize(&c)?)
}

fn mode() -> &'static str {
    if crate::sandbox::disabled() {
        "disabled"
    } else if cfg!(target_os = "macos") {
        "macos-seatbelt"
    } else if cfg!(target_os = "linux") {
        linux_mode()
    } else {
        "unsupported"
    }
}

#[cfg(target_os = "linux")]
fn linux_mode() -> &'static str {
    crate::sandbox::linux_kind()
}
#[cfg(not(target_os = "linux"))]
fn linux_mode() -> &'static str {
    "unsupported"
}

/// `cargo` with a clean environment, in its sandbox. `network`: the fetch step.
fn run_cargo(work: &Path, target_dir: &Path, cache: &Path, network: bool, args: &[&str]) -> Result<()> {
    let src = work.join("src");
    let mut c = sandboxed(work, if network { None } else { Some(target_dir) }, cache, network, "cargo")?;
    c.args(args).current_dir(&src).stdin(Stdio::null());
    c.env("CARGO_TARGET_DIR", target_dir);
    c.env("CARGO_NET_OFFLINE", if network { "false" } else { "true" });
    // `-disable-fp-call-folding`: the compiler otherwise works out `sin`, `exp`, `pow` of constants
    // itself, with the maths library of the machine that builds, and two machines then build
    // programs that differ in the last digit of those constants. With it off, every such call is
    // made when the program runs (see `crates/portable-math`).
    c.env("RUSTFLAGS", format!("--remap-path-prefix={}=/invntr/package --remap-path-prefix={}=/invntr/cargo {SAME_MATHS}", src.display(), cache.display()));
    let out = c.output().with_context(|| format!("could not start cargo {}", args[0]))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.lines().rev().take(25).collect::<Vec<_>>().into_iter().rev().collect();
        bail!("cargo {} failed:\n{}", args[0], tail.join("\n"));
    }
    Ok(())
}

fn tool_version(work: &Path, cache: &Path, tool: &str) -> Result<String> {
    let out = sandboxed(work, None, cache, false, tool)?.arg("-V").current_dir(work).output().with_context(|| format!("{tool} is not installed: install Rust from https://rustup.rs to build compiled instruments"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Inspect a built binary for undefined OS transcendental math symbols (`tools/check_maths.sh` list).
/// Best-effort: returns an empty list if `nm` is not installed.
fn scan_os_math(binary: &Path) -> Vec<String> {
    const NAMES: &[&str] = &[
        "sin", "cos", "tan", "asin", "acos", "atan", "atan2",
        "sinh", "cosh", "tanh", "asinh", "acosh", "atanh",
        "exp", "exp2", "exp10", "expm1", "log", "log2", "log10", "log1p",
        "pow", "hypot", "cbrt", "fmod", "erf", "erfc", "tgamma", "lgamma",
        "sincos", "__sincos_stret", "__exp10",
    ];
    let args: &[&str] = if cfg!(target_os = "macos") { &["-u"] } else { &["-D", "-u"] };
    let Ok(out) = Command::new("nm").args(args).arg(binary).output() else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    let mut found = std::collections::BTreeSet::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some(tok) = line.split_whitespace().last() else { continue };
        let sym = tok.split('@').next().unwrap_or(tok).trim_start_matches('_');
        let base = sym.strip_suffix('f').unwrap_or(sym);
        if NAMES.contains(&sym) || NAMES.contains(&base) {
            found.insert(sym.to_string());
        }
    }
    found.into_iter().collect()
}

/// A command with a cleared environment (only what the Rust tools need), wrapped in the sandbox.
fn sandboxed(work: &Path, target_dir: Option<&Path>, cache: &Path, network: bool, program: &str) -> Result<Command> {
    let real_home = std::env::var_os("HOME").map(PathBuf::from);
    let rustup_home = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).or_else(|| real_home.as_ref().map(|h| h.join(".rustup")));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut writable = vec![work.to_path_buf()];
    if let Some(t) = target_dir {
        if t != work {
            writable.push(t.to_path_buf());
        }
    }
    if network {
        writable.push(cache.to_path_buf());
    }
    #[cfg(not(target_os = "linux"))]
    let mut c = match crate::sandbox::build_profile(&writable, network, real_home.as_deref()) {
        Some(profile) => {
            let mut c = Command::new("/usr/bin/sandbox-exec");
            c.arg("-p").arg(profile).arg(program);
            c
        }
        None if crate::sandbox::disabled() => Command::new(program),
        None => anyhow::bail!("building needs a sandbox, and this system has none Invntr can use; set INVNTR_SANDBOX=0 to build unsandboxed on purpose"),
    };
    // Linux: the home folder hidden; the Rust toolchain shown again read-only; the cargo cache
    // writable while fetching, read-only while building.
    #[cfg(target_os = "linux")]
    let mut c = if crate::sandbox::disabled() {
        Command::new(program)
    } else {
        let home = real_home.clone();
        let mut readable: Vec<PathBuf> = home.iter().flat_map(|h| [h.join(".cargo/bin"), h.join(".rustup")]).collect();
        readable.extend(rustup_home.clone());
        // Wherever the Rust tools really are (a CARGO_HOME elsewhere, a system package), not only ~/.cargo.
        readable.extend(std::env::var_os("CARGO_HOME").map(|c| PathBuf::from(c).join("bin")));
        for tool in ["cargo", "rustc"] {
            if let Some(found) = std::env::split_paths(&path).map(|d| d.join(tool)).find(|p| p.is_file()) {
                readable.extend(found.parent().map(Path::to_path_buf));
                readable.extend(fs::canonicalize(&found).ok().and_then(|r| r.parent().map(Path::to_path_buf)));
            }
        }
        if !network {
            readable.push(cache.to_path_buf());
        }
        match crate::sandbox::linux_kind() {
            "linux-bwrap" => crate::sandbox::bwrap(program, &[], &home.into_iter().collect::<Vec<_>>(), &readable, &writable, network, work)?,
            _ => crate::landlock_sandbox::command(program, &[], &readable, &writable, network, work)?,
        }
    };
    c.env_clear().env("PATH", path).env("HOME", work.join("home")).env("CARGO_HOME", cache).env("TMPDIR", work.join("tmp"));
    if let Some(r) = rustup_home {
        c.env("RUSTUP_HOME", r);
    }
    Ok(c)
}

/// The instrument folder as files (no links).
fn read_tree(dir: &Path) -> Result<Files> {
    fn walk(base: &Path, dir: &Path, out: &mut Files) -> Result<()> {
        for e in fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
            let e = e?;
            let p = e.path();
            let rel = p.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            let ft = e.file_type()?;
            if invntr_registry_core::fingerprint::skipped(&rel) || cargo::built_output(&rel) {
                continue;
            }
            if ft.is_symlink() {
                bail!("{} is a link; a package built from source cannot contain links", p.display());
            }
            if ft.is_dir() {
                walk(base, &p, out)?;
            } else {
                out.insert(rel, fs::read(&p)?);
            }
        }
        Ok(())
    }
    let mut out = Files::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}
