//! Linux without bubblewrap: Landlock, the kernel's own sandbox (Linux 5.13+, network rules 6.7+).
//!
//! An allowlist, applied to the child just before it starts: the system folders read-only, the
//! paths the program needs read-only (`readable`) or writable (`writable`), and nothing else: the
//! home folder, the lab and every other user's files are simply not on the list. With `network`
//! off, TCP connect and bind are refused too. It needs no extra program and no user namespaces, so
//! it works where Ubuntu restricts those. If the kernel cannot enforce all of it, the child is not
//! started: a partial sandbox is not reported as a sandbox.

use anyhow::Result;
use landlock::{Access, AccessFs, AccessNet, CompatLevel, Compatible, PathBeneath, PathFd, RestrictionStatus, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, ABI};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const ABI_NEEDED: ABI = ABI::V4;

/// System folders every program needs to read (and run from).
const SYSTEM: &[&str] = &["/usr", "/lib", "/lib32", "/lib64", "/bin", "/sbin", "/etc", "/opt", "/nix", "/proc", "/sys", "/dev", "/run/systemd/resolve"];

pub fn command(program: &str, args: &[String], readable: &[PathBuf], writable: &[PathBuf], network: bool, cwd: &Path) -> Result<Command> {
    for w in writable {
        std::fs::create_dir_all(w)?;
    }
    let readable: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).chain(readable.iter().cloned()).filter(|p| p.exists()).collect();
    let writable = writable.to_vec();
    let mut c = Command::new(program);
    c.args(args).current_dir(cwd);
    let mut done = false;
    // Safety: runs in the child between fork and exec; it only makes the Landlock system calls.
    unsafe {
        c.pre_exec(move || {
            if done {
                return Ok(());
            }
            done = true;
            restrict(&readable, &writable, network).map_err(|e| std::io::Error::other(format!("the Landlock sandbox could not be set up: {e}")))?;
            Ok(())
        });
    }
    Ok(c)
}

fn restrict(readable: &[PathBuf], writable: &[PathBuf], network: bool) -> std::result::Result<(), String> {
    let abi = ABI_NEEDED;
    let mut rs = Ruleset::default().set_compatibility(CompatLevel::HardRequirement).handle_access(AccessFs::from_all(abi)).map_err(|e| e.to_string())?;
    if !network {
        rs = rs.handle_access(AccessNet::from_all(abi)).map_err(|e| e.to_string())?;
    }
    let mut created = rs.create().map_err(|e| e.to_string())?;
    for p in readable {
        if let Ok(fd) = PathFd::new(p) {
            let access = if p.is_dir() { AccessFs::from_read(abi) } else { AccessFs::from_read(abi) & AccessFs::from_file(abi) };
            created = created.add_rule(PathBeneath::new(fd, access)).map_err(|e| e.to_string())?;
        }
    }
    for p in writable.iter().map(PathBuf::as_path).chain([Path::new("/dev/null"), Path::new("/dev/tty"), Path::new("/dev/zero")]) {
        if let Ok(fd) = PathFd::new(p) {
            let access = if p.is_dir() { AccessFs::from_all(abi) } else { AccessFs::from_file(abi) };
            created = created.add_rule(PathBeneath::new(fd, access)).map_err(|e| e.to_string())?;
        }
    }
    let status: RestrictionStatus = created.restrict_self().map_err(|e| e.to_string())?;
    if status.ruleset != RulesetStatus::FullyEnforced {
        return Err("this kernel cannot enforce the whole sandbox (Landlock with network rules needs Linux 6.7 or newer)".into());
    }
    Ok(())
}
