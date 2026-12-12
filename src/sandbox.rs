//! Process sandboxing for instrument subprocesses.
//!
//! Instruments run in a tight bullpen:
//!   - On macOS, every instrument subprocess is wrapped in `sandbox-exec` (Seatbelt):
//!     * no network access at all (`deny network*`);
//!     * no filesystem writes outside the run's ephemeral scratch directory and `/dev/{null,zero,dtracehelper,tty}`;
//!     * no reads of the lab root (journal, admissions, object store, sibling scratch runs)
//!       or sensitive user folders (`~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube`, `~/.docker`,
//!       `~/.netrc`, `~/.git-credentials`, `~/.npmrc`, `~/.pypirc`, `~/Library/Keychains`).
//!   - For `uv run ... --script <path>` commands, the kernel resolves (and syncs if missing)
//!     the script's pinned Python environment *before* entering the sandbox, then runs that
//!     Python binary directly inside the sandbox so the instrument never needs write access
//!     to `uv`'s cache or network access at runtime.
//!   - Set `INVNTR_SANDBOX=0` (or the older `BENCH_SANDBOX=0`) (or `off` / `none`) to disable sandboxing; the journal records
//!     `"sandbox"` on every run so unsandboxed runs are always visible.

use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

static UV_SYNC_LOCK: Mutex<()> = Mutex::new(());

pub struct Prepared {
    pub command: Command,
    pub mode: &'static str,
}

pub fn disabled() -> bool {
    crate::setting("SANDBOX")
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "none"))
}

/// If `cmd` is `uv run [--quiet ...] --script <script> [args...]`, resolves the script's
/// isolated Python interpreter on the host side so the sandboxed child runs Python directly
/// without needing write access to `~/.cache/uv` or network access.
fn resolve_uv_script(cmd: &[String]) -> Result<Vec<String>> {
    if cmd.first().map(String::as_str) != Some("uv") || cmd.get(1).map(String::as_str) != Some("run") {
        return Ok(cmd.to_vec());
    }
    let Some(pos) = cmd.iter().position(|a| a == "--script") else {
        return Ok(cmd.to_vec());
    };
    let Some(script) = cmd.get(pos + 1) else {
        return Ok(cmd.to_vec());
    };
    let rest = &cmd[pos + 2..];

    let python = find_synced_uv_python(script)?;
    let mut resolved = Vec::with_capacity(2 + rest.len());
    resolved.push(python);
    resolved.push(script.clone());
    resolved.extend_from_slice(rest);
    Ok(resolved)
}

fn uv_python_find(script: &str) -> Result<Option<String>> {
    let out = Command::new("uv")
        .args(["python", "find", "--script", script])
        .stdin(Stdio::null())
        .output()
        .context("could not run `uv python find --script`")?;
    if !out.status.success() {
        return Ok(None);
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        Ok(None)
    } else {
        Ok(Some(path))
    }
}

fn find_synced_uv_python(script: &str) -> Result<String> {
    if let Some(p) = uv_python_find(script)? {
        if p.contains("/environments-v2/") && Path::new(&p).is_file() {
            return Ok(p);
        }
    }
    let _guard = UV_SYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Re-check after acquiring lock in case a parallel sweep worker just synced it.
    if let Some(p) = uv_python_find(script)? {
        if p.contains("/environments-v2/") && Path::new(&p).is_file() {
            return Ok(p);
        }
    }
    let sync = Command::new("uv")
        .args(["sync", "--quiet", "--script", script])
        .stdin(Stdio::null())
        .output()
        .context("could not run `uv sync --script`")?;
    if !sync.status.success() {
        let stderr = String::from_utf8_lossy(&sync.stderr);
        bail!("uv sync --script {script} failed: {}", stderr.trim());
    }
    uv_python_find(script)?
        .filter(|p| Path::new(p).is_file())
        .with_context(|| format!("uv could not find python for script {script}"))
}

#[cfg(target_os = "macos")]
fn sb_quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(target_os = "macos")]
fn canonical_or_self(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(target_os = "macos")]
fn build_seatbelt_profile(lab_root: &Path, instruments_dir: &Path, scratch: &Path, real_home: Option<&Path>) -> String {
    let lab = canonical_or_self(lab_root);
    let inst = canonical_or_self(instruments_dir);
    let scr = canonical_or_self(scratch);

    let mut deny_reads = Vec::new();
    // Deny reading lab data (journal, admissions, objects, studies, sibling scratch dirs).
    // Denying file-read-data on lab_root keeps file-read-metadata working for path traversal
    // into lab_root/scratch/<id>, while denying file-read* on the specific top-level lab files
    // makes existence checks like os.path.exists("../../journal.jsonl") cleanly return False.
    deny_reads.push(format!("  (subpath {})", sb_quote(&lab.join("objects"))));
    deny_reads.push(format!("  (literal {})", sb_quote(&lab.join("journal.jsonl"))));
    deny_reads.push(format!("  (literal {})", sb_quote(&lab.join("admissions.json"))));
    deny_reads.push(format!("  (literal {})", sb_quote(&lab.join("studies.json"))));
    deny_reads.push(format!("  (literal {})", sb_quote(&lab.join("view.html"))));

    if let Some(home) = real_home {
        let h = canonical_or_self(home);
        for rel in [
            ".ssh",
            ".aws",
            ".gnupg",
            ".kube",
            ".docker",
            ".netrc",
            ".git-credentials",
            ".npmrc",
            ".pypirc",
            "Library/Keychains",
            ".invntr-registry",
        ] {
            deny_reads.push(format!("  (subpath {})", sb_quote(&h.join(rel))));
        }
    }
    for f in agent_secrets() {
        deny_reads.push(format!("  (literal {})", sb_quote(&f)));
    }
    // The home folder's contents are unreadable (names stay visible, so paths resolve); the
    // places interpreters and toolchains live are readable again below.
    let (home_deny, home_allow) = match real_home.map(canonical_or_self) {
        Some(h) => (
            format!("(deny file-read-data\n  (subpath {}))\n", sb_quote(&h)),
            home_allowlist(&h).iter().map(|p| format!("  (subpath {})", sb_quote(&canonical_or_self(p)))).collect::<Vec<_>>().join("\n"),
        ),
        None => (String::new(), String::new()),
    };

    format!(
        "(version 1)\n\
(allow default)\n\
(deny network*)\n\
(deny file-write*)\n\
(allow file-write*\n\
  (subpath {scr})\n\
  (literal \"/dev/null\")\n\
  (literal \"/dev/zero\")\n\
  (literal \"/dev/dtracehelper\")\n\
  (literal \"/dev/tty\"))\n\
{home_deny}\
(deny file-read-data\n\
  (subpath {lab}))\n\
(deny file-read*\n\
{deny_reads})\n\
(allow file-read-data\n\
{home_allow}\n\
  (subpath {scr})\n\
  (subpath {inst}))\n\
(allow file-read*\n\
  (subpath {scr})\n\
  (subpath {inst}))\n",
        scr = sb_quote(&scr),
        lab = sb_quote(&lab),
        inst = sb_quote(&inst),
        deny_reads = deny_reads.join("\n"),
        home_deny = home_deny,
        home_allow = home_allow,
    )
}

/// The only places under the home folder an instrument may read: where interpreters, their
/// environments and toolchains live. Everything else in the home folder (documents, keys,
/// configuration, other projects) is unreadable to instruments, on every platform.
pub fn home_allowlist(home: &Path) -> Vec<PathBuf> {
    let mut r: Vec<PathBuf> = [".pyenv", ".local", ".cache/uv", ".cargo", ".rustup", "miniconda3", "anaconda3", "miniforge3", "mambaforge", ".conda", "Library/Python"]
        .iter()
        .map(|rel| home.join(rel))
        .collect();
    for k in ["UV_CACHE_DIR", "UV_PYTHON_INSTALL_DIR", "RUSTUP_HOME", "CARGO_HOME"] {
        if let Some(v) = std::env::var_os(k) {
            r.push(PathBuf::from(v));
        }
    }
    // The kernel's own folder, where the lab's compiled instruments may sit ({bench_bin}).
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        r.push(d);
    }
    r
}

/// Private places no build may read, under the real home.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PRIVATE_HOME: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".docker", ".netrc", ".git-credentials", ".npmrc", ".pypirc", "Library/Keychains", ".invntr/agent.key", ".invntr/registry.json", ".invntr-registry", ".cargo/credentials", ".cargo/credentials.toml"];

/// The agent's private files wherever `INVNTR_HOME` puts them: its key and its registry settings.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn agent_secrets() -> Vec<PathBuf> {
    let home = crate::setting("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".invntr"));
    #[cfg(target_os = "macos")]
    let home = canonical_or_self(&home);
    vec![home.join("agent.key"), home.join("registry.json")]
}

/// The seatbelt profile for building a package from source (`invntr build`): writes only to
/// `writable`, network only when `network` (the fetch step), no reads of private files.
/// `None` when the sandbox is off or the platform has none.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn build_profile(writable: &[PathBuf], network: bool, real_home: Option<&Path>) -> Option<String> {
    if disabled() || !cfg!(target_os = "macos") {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let writes: Vec<String> = writable.iter().map(|w| format!("  (subpath {})", sb_quote(&canonical_or_self(w)))).collect();
        let mut deny_reads = vec![];
        if let Some(h) = real_home.map(canonical_or_self) {
            for rel in PRIVATE_HOME {
                deny_reads.push(format!("  (subpath {})", sb_quote(&h.join(rel))));
            }
        }
        for f in agent_secrets() {
            deny_reads.push(format!("  (literal {})", sb_quote(&f)));
        }
        return Some(format!(
            "(version 1)\n(allow default)\n{net}(deny file-write*)\n(allow file-write*\n{writes}\n  (literal \"/dev/null\")\n  (literal \"/dev/zero\")\n  (literal \"/dev/dtracehelper\")\n  (literal \"/dev/tty\"))\n(deny file-read*\n{deny})\n",
            net = if network { "" } else { "(deny network*)\n" },
            writes = writes.join("\n"),
            deny = deny_reads.join("\n"),
        ));
    }
    #[allow(unreachable_code)]
    {
        let _ = (writable, network, real_home);
        None
    }
}

/// Linux: bubblewrap (`bwrap`). The whole file system read-only; the home folder and the lab
/// hidden (an empty tmpfs over each), then the paths the program needs shown again read-only
/// (`readable`) or writable (`writable`); a private /tmp, /dev and /proc; no network unless
/// `network`; its own process, IPC and UTS namespaces; dies with its parent.
#[cfg(target_os = "linux")]
pub fn bwrap(program: &str, args: &[String], hidden: &[PathBuf], readable: &[PathBuf], writable: &[PathBuf], network: bool, cwd: &Path) -> Result<Command> {
    let bin = bwrap_bin()?;
    let mut c = Command::new(bin);
    c.args(["--die-with-parent", "--new-session", "--unshare-all"]);
    if network {
        c.arg("--share-net");
    }
    c.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
    for h in hidden.iter().filter(|p| p.exists()) {
        c.arg("--tmpfs").arg(h);
    }
    for r in readable.iter().filter(|p| p.exists()) {
        c.arg("--ro-bind").arg(r).arg(r);
    }
    for w in writable {
        fs::create_dir_all(w)?;
        c.arg("--bind").arg(w).arg(w);
    }
    c.arg("--chdir").arg(cwd).arg("--").arg(program).args(args);
    Ok(c)
}

/// Which Linux sandbox this machine gets: bubblewrap where it can make a sandbox (the stronger:
/// separate namespaces, the file system read-only), else Landlock (the kernel's own; Ubuntu 24.04
/// restricts the user namespaces bubblewrap needs, Landlock needs none).
#[cfg(target_os = "linux")]
pub fn linux_kind() -> &'static str {
    if bwrap_bin().is_ok() { "linux-bwrap" } else { "linux-landlock" }
}

/// Where bubblewrap is, once checked to work here (it needs unprivileged user namespaces).
#[cfg(target_os = "linux")]
fn bwrap_bin() -> Result<PathBuf> {
    static FOUND: std::sync::OnceLock<std::result::Result<PathBuf, String>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let Some(bin) = std::env::split_paths(&path).map(|d| d.join("bwrap")).find(|p| p.is_file()) else {
                return Err("instruments run in a sandbox, and on Linux that is bubblewrap, which is not installed: install it (apt install bubblewrap, dnf install bubblewrap, pacman -S bubblewrap), or set INVNTR_SANDBOX=0 to run unsandboxed on purpose".into());
            };
            let ok = Command::new(&bin).args(["--ro-bind", "/", "/", "--unshare-all", "--", "true"]).stdin(Stdio::null()).output();
            match ok {
                Ok(o) if o.status.success() => Ok(bin),
                Ok(o) => Err(format!("bubblewrap is installed but cannot make a sandbox here ({}): unprivileged user namespaces may be off (sysctl kernel.unprivileged_userns_clone=1, or Ubuntu's AppArmor bwrap profile); or set INVNTR_SANDBOX=0 to run unsandboxed on purpose", String::from_utf8_lossy(&o.stderr).trim())),
                Err(e) => Err(format!("could not start bubblewrap: {e}")),
            }
        })
        .clone()
        .map_err(|e| anyhow::anyhow!(e))
}

/// The paths a sandboxed instrument may read under the home folder: where uv keeps Python
/// environments, and where the kernel's own compiled instruments sit.
#[cfg(target_os = "linux")]
fn instrument_readable(home: Option<&Path>, instruments_dir: &Path) -> Vec<PathBuf> {
    let mut r = vec![instruments_dir.to_path_buf()];
    if let Some(h) = home {
        r.extend(home_allowlist(h));
    }
    r
}

/// Builds the instrument subprocess `Command`, wrapped in the OS sandbox unless explicitly disabled.
pub fn prepare(cmd: &[String], lab_root: &Path, instruments_dir: &Path, inst_dir: &Path, scratch: &Path) -> Result<Prepared> {
    let real_scratch = fs::canonicalize(scratch).unwrap_or_else(|_| scratch.to_path_buf());
    let tmp_dir = real_scratch.join("tmp");
    let home_dir = real_scratch.join("home");
    let mpl_dir = tmp_dir.join("mpl");
    let xdg_cache = tmp_dir.join("cache");
    let xdg_config = tmp_dir.join("config");
    fs::create_dir_all(&mpl_dir)?;
    fs::create_dir_all(&xdg_cache)?;
    fs::create_dir_all(&xdg_config)?;
    fs::create_dir_all(&home_dir)?;

    let real_home = std::env::var_os("HOME").map(PathBuf::from);
    let disabled = disabled();

    let resolved = if !disabled {
        resolve_uv_script(cmd)?
    } else {
        cmd.to_vec()
    };

    #[cfg(target_os = "macos")]
    let (mut command, mode) = if disabled {
        let mut c = Command::new(&resolved[0]);
        c.args(&resolved[1..]);
        (c, "disabled")
    } else {
        let profile = build_seatbelt_profile(lab_root, instruments_dir, &real_scratch, real_home.as_deref());
        let mut c = Command::new("/usr/bin/sandbox-exec");
        c.arg("-p").arg(profile).arg(&resolved[0]).args(&resolved[1..]);
        (c, "macos-seatbelt")
    };

    #[cfg(target_os = "linux")]
    let (mut command, mode) = if disabled {
        let mut c = Command::new(&resolved[0]);
        c.args(&resolved[1..]);
        (c, "disabled")
    } else {
        let hidden: Vec<PathBuf> = real_home.iter().cloned().chain(std::iter::once(fs::canonicalize(lab_root).unwrap_or_else(|_| lab_root.to_path_buf()))).collect();
        let readable = instrument_readable(real_home.as_deref(), &fs::canonicalize(instruments_dir).unwrap_or_else(|_| instruments_dir.to_path_buf()));
        let writable = std::slice::from_ref(&real_scratch);
        match linux_kind() {
            "linux-bwrap" => (bwrap(&resolved[0], &resolved[1..], &hidden, &readable, writable, false, &real_scratch)?, "linux-bwrap"),
            _ => (crate::landlock_sandbox::command(&resolved[0], &resolved[1..], &readable, writable, false, &real_scratch)?, "linux-landlock"),
        }
    };

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let (mut command, mode) = {
        let _ = (lab_root, instruments_dir, real_home);
        if !disabled {
            bail!("instruments run in a sandbox, and this system has none Invntr can use (macOS or Linux with bubblewrap); set INVNTR_SANDBOX=0 to run unsandboxed on purpose");
        }
        let mut c = Command::new(&resolved[0]);
        c.args(&resolved[1..]);
        (c, "disabled")
    };

    // Own process group, so a timeout kills the whole tree.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);

    command
        .current_dir(&real_scratch)
        .env("BENCH_INSTRUMENT_DIR", inst_dir)
        .env("TMPDIR", &tmp_dir)
        .env("TEMP", &tmp_dir)
        .env("TMP", &tmp_dir)
        .env("HOME", &home_dir)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("MPLCONFIGDIR", &mpl_dir)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        // Issue #42: with this set, Python looks for every module's cached bytecode, the
        // instrument's own included, under that folder instead of beside the source, so bytecode
        // kept there would run in place of the instrument's files while their fingerprint stays
        // the same. Removed for every run, whatever sandbox it runs in (the environment is set
        // here, after the sandbox is chosen). The kernel passes the rest of the caller's
        // environment through (docs/run-records.md). Builds start from an empty environment
        // (src/build.rs), so this never reaches one.
        .env_remove("PYTHONPYCACHEPREFIX");

    Ok(Prepared { command, mode })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn profile_quotes_paths_and_blocks_network_and_writes() {
        let p = build_seatbelt_profile(
            Path::new("/tmp/lab"),
            Path::new("/tmp/instruments"),
            Path::new("/tmp/lab/scratch/r0001"),
            Some(Path::new("/Users/test")),
        );
        assert!(p.contains("(deny network*)"));
        assert!(p.contains("(deny file-write*)"));
        assert!(p.contains("(deny file-read-data"));
        assert!(p.contains(".ssh"));
    }

    /// Issue #42: whatever the caller's environment holds, an instrument is started without
    /// `PYTHONPYCACHEPREFIX` (it would let bytecode kept outside the folder run in place of the
    /// instrument's own modules), and still with `PYTHONDONTWRITEBYTECODE`.
    #[test]
    fn python_s_bytecode_cache_is_never_pointed_elsewhere() {
        let base = std::env::temp_dir().join(format!("invntr-sandbox-pycache-{}", std::process::id()));
        let (lab, inst, scratch) = (base.join("lab"), base.join("instruments"), base.join("lab/scratch/r0001"));
        for d in [&lab, &inst, &scratch] {
            fs::create_dir_all(d).unwrap();
        }
        let p = prepare(&["python3".into(), "run.py".into()], &lab, &inst, &inst.join("x"), &scratch).unwrap();
        let env: std::collections::HashMap<String, Option<String>> = p.command.get_envs().map(|(k, v)| (k.to_string_lossy().to_string(), v.map(|v| v.to_string_lossy().to_string()))).collect();
        assert_eq!(env.get("PYTHONPYCACHEPREFIX"), Some(&None), "removed from the program's environment: {env:?}");
        assert_eq!(env.get("PYTHONDONTWRITEBYTECODE"), Some(&Some("1".to_string())));
        let _ = fs::remove_dir_all(&base);
    }
}
