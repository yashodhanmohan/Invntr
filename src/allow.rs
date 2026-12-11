//! A session's allowlist: the instruments this session may run, set by whoever starts the server.
//!
//! `invntr mcp --allow=beam,pendulum` (and/or `--allow-file=PATH`) starts a server whose agent
//! still sees the whole catalogue (`tools/list`'s meta-tools, `invntr_instruments`, registry
//! searches) but may make only the listed instruments do anything: run, sweep, calibrate, replay,
//! admit (a selftest builds and runs the program), install from the registry, verify registry
//! jobs, run recipe steps, replay runs for a page, or hand them to a blind reviewer. No tool widens
//! the list. Without the flags nothing changes.
//!
//! The check sits in the lab (`Lab::may`), so every path that starts an instrument's program
//! meets it: `run::execute` and `run::admit` check it before anything is journalled, and sweeps,
//! calibrations, recipes, published replays and reviews check it up front, before their first run.
//! The MCP server also checks a call's named instrument before dispatch, so a call outside the
//! list is refused with its own class (`not_allowed` / `outside_allowlist`) and a next step the
//! agent can take. See docs/allowlist.md.

use crate::refusal::{Reason, Refusal};
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Allowlist {
    names: BTreeSet<String>,
    /// Where the list came from, for messages: "--allow", "--allow-file=PATH", both.
    from: String,
}

/// An instrument name as the lab accepts it (`instrument.rs`): lowercase letters, digits, `_`.
fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 48 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Names in a list: separated by commas, spaces or new lines; `#` starts a comment to the end of
/// its line.
fn names_in(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or(""))
        .flat_map(|l| l.split(|c: char| c == ',' || c.is_whitespace()))
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

/// Whether `path` is, or would be, inside `dir`, links and `..` resolved by the system. A path that
/// cannot be resolved (it climbs with `..` through a folder that does not exist) counts as inside:
/// the question is asked before a write, and the answer must not be "outside" by mistake.
pub fn inside(dir: &Path, path: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else { return false };
    let mut head: PathBuf = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tail = vec![];
    let real = loop {
        match head.canonicalize() {
            Ok(r) => break r,
            Err(_) => match (head.file_name().map(|n| n.to_os_string()), head.parent().map(Path::to_path_buf)) {
                (Some(n), Some(p)) => {
                    tail.push(n);
                    head = p;
                }
                _ => return true,
            },
        }
    };
    tail.iter().rev().fold(real, |p, n| p.join(n)).starts_with(&dir)
}

impl Allowlist {
    /// The allowlist the command line sets, if any: every `--allow=a,b` and every
    /// `--allow-file=PATH`, together (their union). Fails closed: a flag with no names, a name the
    /// lab could never have, or a file that cannot be read stops the server from starting; it never
    /// means "everything".
    pub fn from_args(args: &[String]) -> Result<Option<Allowlist>> {
        let mut names = BTreeSet::new();
        let mut from = vec![];
        let mut given = false;
        for a in args {
            let (list, src) = if let Some(v) = a.strip_prefix("--allow=") {
                (names_in(v), "--allow".to_string())
            } else if let Some(p) = a.strip_prefix("--allow-file=") {
                let text = std::fs::read_to_string(p).with_context(|| format!("--allow-file: cannot read {p}; the server does not start without its allowlist"))?;
                (names_in(&text), format!("--allow-file={p}"))
            } else if a == "--allow" || a == "--allow-file" {
                bail!("{a} needs a value: {a}=... (the server does not start without its allowlist)");
            } else if a.trim_start_matches('-').to_ascii_lowercase().starts_with("allow") {
                // `--allowlist=a`, `--allowed=a`, `--Allow=a`, `-allow=a`, `--allow-files=x`: a slip
                // of the hand must not start a server with no list.
                bail!("{a:?} is not an option this server knows; the allowlist options are --allow=a,b and --allow-file=PATH. The server does not start: an option it ignored would leave every instrument callable");
            } else {
                continue;
            };
            given = true;
            if list.is_empty() {
                bail!("{src} names no instrument; an empty allowlist would allow nothing. Name at least one instrument, or leave the flag out to allow every admitted one");
            }
            if let Some(bad) = list.iter().find(|n| !valid(n)) {
                bail!("{src}: {bad:?} is not an instrument name (lowercase letters, digits and _)");
            }
            names.extend(list);
            from.push(src);
        }
        Ok(given.then(|| Allowlist { names, from: from.join(" and ") }))
    }

    pub fn of(names: &[String], from: &str) -> Allowlist {
        Allowlist { names: names.iter().cloned().collect(), from: from.into() }
    }

    pub fn permits(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub fn names(&self) -> Vec<String> {
        self.names.iter().cloned().collect()
    }

    /// The refusal for `name`: what was asked, what this session may run, and that the list is
    /// not the agent's to change.
    pub fn refusal(&self, name: &str, action: &str) -> anyhow::Error {
        Refusal::new(
            Reason::OutsideAllowlist,
            name,
            format!(
                "{name} is not on this session's allowlist, so it cannot {action} here; nothing ran. This session may run: {}. The list was set when the session started ({}) and cannot be changed from inside it",
                self.names().join(", "),
                self.from
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_and_files_together_and_nothing_without_them() {
        assert!(Allowlist::from_args(&args(&["mcp", "--max-inline-tools=20"])).unwrap().is_none());
        let dir = std::env::temp_dir().join(format!("invntr-allow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("allow.txt");
        std::fs::write(&f, "# the beam study\nbeam_static\npendulum, # the swing\n").unwrap();
        let a = Allowlist::from_args(&args(&["--allow=k01,k02", &format!("--allow-file={}", f.display())])).unwrap().unwrap();
        assert_eq!(a.names(), ["beam_static", "k01", "k02", "pendulum"]);
        assert!(a.permits("k01") && !a.permits("k03"));
        let e = format!("{:#}", a.refusal("k03", "run"));
        assert!(e.contains("k03 is not on this session's allowlist") && e.contains("beam_static, k01, k02, pendulum") && e.contains("--allow and --allow-file="), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_fails_closed() {
        for bad in [&["--allow="][..], &["--allow= , "], &["--allow"], &["--allow=Beam"], &["--allow-file=/no/such/file"]] {
            assert!(Allowlist::from_args(&args(bad)).is_err(), "{bad:?} must stop the server, not allow everything");
        }
        // A near miss is not "no list": it stops the server too.
        for bad in ["--allowlist=a1", "--allowed=a1", "--Allow=a1", "-allow=a1", "--allow-files=x", "--ALLOW-FILE=x", "--allow_file=x"] {
            let e = Allowlist::from_args(&args(&["--max-inline-tools=20", bad])).unwrap_err();
            assert!(format!("{e:#}").contains("--allow=a,b and --allow-file=PATH"), "{bad}: {e:#}");
        }
    }

    #[test]
    fn inside_sees_through_links_dots_and_missing_folders() {
        let base = std::env::temp_dir().join(format!("invntr-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let shelf = base.join("instruments");
        std::fs::create_dir_all(shelf.join("a1")).unwrap();
        std::fs::create_dir_all(base.join("out")).unwrap();
        for p in [shelf.clone(), shelf.join("a1"), shelf.join("new/report.md"), base.join("out/../instruments/x"), base.join("missing/../instruments/x")] {
            assert!(inside(&shelf, &p), "{} is inside", p.display());
        }
        for p in [base.clone(), base.join("out"), base.join("out/new/report.md"), base.join("instruments-2/x")] {
            assert!(!inside(&shelf, &p), "{} is outside", p.display());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&shelf, base.join("link")).unwrap();
            assert!(inside(&shelf, &base.join("link/new")), "a link into the shelf is inside");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
