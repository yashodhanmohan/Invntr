//! Planned upgrades (issue #11, plan step 8): stage the next version of an admitted instrument,
//! see what is staged, withdraw it. The switch is plan step 9 and is not here.
//!
//! `invntr upgrade stage <name> --from=<folder>` copies the next version into a mirror of the
//! shelf beside the instruments folder (`.invntr-staged/<id>/`), grades it there, and writes `next`
//! into the instrument's admission entry. The gate never reads `next`: the admitted files keep
//! running, and a next version that fails never touches their admission.
//!
//! The one property this module is built around: **the files the staged selftest runs are a
//! private copy the kernel made, and the fingerprint recorded for `next` is taken from that copy.**
//! The source folder is read once, file by file, into the mirror; the live shelf is read once into
//! a second copy (`from/`), whose fingerprint must equal the admission before its known answers are
//! used. The mirror holds no links: every file a staged instrument's `hash_files` reaches outside
//! its own folder (`drawing`'s `{dir}/../solid/bin/bench-solid`) is copied into the mirror too, and
//! the sandbox of a staged run reads the mirror in place of the instruments folder. So nothing done
//! to the live shelf or the source folder while the selftest runs (a file replaced, a folder
//! renamed, a link re-pointed, a disk mounted over it) reaches the files that run.
//!
//! What it does not cover: a process that writes into the kernel's own mirror while the selftest
//! runs (the same person, or an agent with their file access, who could as well edit
//! `admissions.json`). The fingerprint is taken before and after the grading and must not move, but
//! a check at the two ends cannot see files swapped in and back out between them (pull request
//! #53). docs/upgrades.md says so.

use crate::instrument::{self, Instrument};
use crate::lab::{now, Admission, Lab};
use crate::run::{self, Plan};
use anyhow::{bail, Context, Result};
use invntr_registry_core::{cargo, Files};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub const USAGE: &str = "invntr upgrade stage <name> --from=<folder> [--with=<name>,...] [--accept-loosened] | upgrade status [<name>] | upgrade withdraw <name>";

/// The folder beside the instruments folder that holds every mirror.
pub const STAGED_DIR: &str = ".invntr-staged";

/// `kind` of the journal record of a staged known answer: not `selftest`, so no reader that
/// counts admissions (the viewer, `invntr agree`, a published page, registry verification) takes
/// it for one. Its `upgrade` field names the mirror.
pub const STAGED_SELFTEST: &str = "staged_selftest";

/// `invntr upgrade ...`: the report, and whether it did what was asked (exit 0) or not (exit 2).
pub fn main(lab: &Lab, args: &[String]) -> Result<(Value, bool)> {
    let flag = |name: &str| -> Option<String> {
        let eq = format!("--{name}=");
        args.iter().enumerate().find_map(|(i, a)| a.strip_prefix(&eq).map(String::from).or_else(|| (a == &format!("--{name}")).then(|| args.get(i + 1).cloned()).flatten()))
    };
    let positional: Vec<&String> = {
        let mut out = vec![];
        let mut skip = false;
        for a in args.iter().skip(1) {
            if skip {
                skip = false;
                continue;
            }
            if a == "--from" || a == "--with" {
                skip = true;
                continue;
            }
            if !a.starts_with("--") {
                out.push(a);
            }
        }
        out
    };
    match args.first().map(String::as_str) {
        Some("stage") => {
            let name = positional.first().context("invntr upgrade stage <name> --from=<folder>")?;
            if name.contains('@') {
                bail!("staging a version from the registry (name@version) is not built yet (plan step 10 of issue #11); stage from a folder: invntr upgrade stage {} --from=<folder>", name.split('@').next().unwrap_or(name));
            }
            let from = flag("from").context("invntr upgrade stage <name> --from=<folder>: the folder that holds the next version")?;
            let with: Vec<String> = flag("with").map(|w| w.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
            let accept = args.iter().any(|a| a == "--accept-loosened");
            if let Some(bad) = args[1..].iter().find(|a| a.starts_with("--") && !["--from", "--with", "--accept-loosened"].iter().any(|k| a.as_str() == *k || a.starts_with(&format!("{k}=")))) {
                bail!("invntr upgrade stage: {bad:?} is not an option ({USAGE})");
            }
            let out = stage(lab, name, Path::new(&from), &with, accept)?;
            let ok = out["registered"] == true;
            Ok((out, ok))
        }
        Some("status") => Ok((status(lab, positional.first().map(|s| s.as_str()))?, true)),
        Some("withdraw") => Ok((withdraw(lab, positional.first().context("invntr upgrade withdraw <name>")?)?, true)),
        Some("switch") => bail!("invntr upgrade switch is not built yet (plan step 9 of issue #11); a staged version waits in its mirror, and the admitted one keeps running"),
        _ => bail!("usage: {USAGE}"),
    }
}

// ---- where the mirrors live

struct Shelf {
    /// The instruments folder, resolved once: every path below is built from this real path, so a
    /// link to the instruments folder re-pointed during staging does not move what runs.
    live: PathBuf,
    /// `<live>/../.invntr-staged`, a real folder (never a link).
    root: PathBuf,
}

fn shelf(lab: &Lab, create: bool) -> Result<Shelf> {
    let live = fs::canonicalize(&lab.instruments).with_context(|| format!("cannot find the instruments folder {}", lab.instruments.display()))?;
    let parent = live.parent().context("the instruments folder has no parent folder to keep staged versions in")?;
    let root = parent.join(STAGED_DIR);
    match fs::symlink_metadata(&root) {
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => bail!("{} is not a plain folder (a link or a file); staged versions are kept only in a real folder beside the instruments folder. Move it away and stage again", root.display()),
        Ok(_) => {}
        Err(_) if create => fs::create_dir(&root).with_context(|| format!("cannot make {}", root.display()))?,
        Err(_) => {}
    }
    if create {
        // Ignored by git wherever the shelf is a checkout, without touching the project's own
        // .gitignore: staged copies are never committed.
        let gi = root.join(".gitignore");
        if !gi.exists() {
            fs::write(&gi, "# Made by invntr upgrade stage: staged versions of instruments, never committed.\n*\n")?;
        }
    }
    Ok(Shelf { live, root })
}

/// A mirror's folder from its id, never from a path written in `admissions.json` (which any
/// writer of the lab can edit): `u` and 16 lowercase hex digits, directly in `.invntr-staged`.
fn mirror_dir(shelf: &Shelf, id: &str) -> Result<PathBuf> {
    if id.len() != 17 || !id.starts_with('u') || !id[1..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        bail!("{id:?} is not the id of a staged version");
    }
    Ok(shelf.root.join(id))
}

/// Deletes a mirror by its id: only a real folder (not a link) directly in `.invntr-staged`. The
/// mirror holds no links, and `remove_dir_all` does not follow one, so nothing outside it goes.
fn delete_mirror(shelf: &Shelf, id: &str) -> Result<bool> {
    let p = mirror_dir(shelf, id)?;
    match fs::symlink_metadata(&p) {
        Err(_) => Ok(false),
        Ok(m) if m.file_type().is_dir() => {
            fs::remove_dir_all(&p).with_context(|| format!("cannot delete {}", p.display()))?;
            Ok(true)
        }
        Ok(_) => bail!("{} is not a folder the kernel made; it was left alone", p.display()),
    }
}

fn new_id() -> Result<String> {
    let mut b = [0u8; 8];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("no randomness from the system: {e}"))?;
    Ok(format!("u{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()))
}

// ---- copies

/// A path with `.` and `..` worked out by text, without asking the disk (which could answer
/// differently a moment later). `{dir}/../solid/bin/x` becomes `<shelf>/solid/bin/x`.
fn normal(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Copies the folder `src` into `dest` (made new), reading each file once, as a regular file
/// (`lab::open_regular`: no link at the last step, no pipe), and returns what it wrote. A link, a
/// pipe or anything else that is not a regular file or a folder stops the copy. Files the
/// fingerprint never covers (`__pycache__`, `.DS_Store`, `*.pyc`) are left out; `keep` leaves out
/// more (a source package's `bin/` and `target/`). Permission bits are kept (programs stay
/// executable).
fn copy_tree(src: &Path, dest: &Path, keep: &dyn Fn(&str) -> bool) -> Result<Files> {
    fn walk(base: &Path, dir: &Path, dest: &Path, keep: &dyn Fn(&str) -> bool, out: &mut Files) -> Result<()> {
        let mut entries = vec![];
        for e in fs::read_dir(dir).with_context(|| format!("cannot list {}", dir.display()))? {
            entries.push(e?);
        }
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name();
            let Some(name) = name.to_str() else { bail!("{} has a name that is not valid UTF-8; it cannot be staged", e.path().display()) };
            if invntr_registry_core::fingerprint::skipped_name(name) {
                continue;
            }
            let p = e.path();
            let rel = p.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            if !keep(&rel) {
                continue;
            }
            let ft = e.file_type()?;
            if ft.is_symlink() {
                bail!("{} is a symbolic link; staging copies regular files and folders only", p.display());
            } else if ft.is_dir() {
                fs::create_dir(dest.join(&rel))?;
                walk(base, &p, dest, keep, out)?;
            } else if ft.is_file() {
                let bytes = copy_file(&p, &dest.join(&rel))?;
                out.insert(rel, bytes);
            } else {
                bail!("{} is {}; staging copies regular files and folders only", p.display(), crate::lab::kind_of(&ft));
            }
        }
        Ok(())
    }
    fs::create_dir_all(dest)?;
    let mut out = Files::new();
    walk(src, src, dest, keep, &mut out)?;
    Ok(out)
}

/// One file, read once as a regular file and written new at `to` with the same permission bits.
fn copy_file(from: &Path, to: &Path) -> Result<Vec<u8>> {
    let mut f = crate::lab::open_regular(from).with_context(|| format!("cannot read {}", from.display()))?;
    let mut bytes = vec![];
    f.read_to_end(&mut bytes)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut w = fs::OpenOptions::new().write(true).create_new(true).open(to).with_context(|| format!("cannot write {}", to.display()))?;
    w.write_all(&bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = f.metadata()?.permissions().mode() & 0o777;
        fs::set_permissions(to, fs::Permissions::from_mode(mode))?;
    }
    Ok(bytes)
}

/// The `hash_files` entries of `inst` that lie outside its own folder, as paths relative to
/// `shelf_dir` (`solid/bin/bench-solid`). One outside the shelf cannot be copied into the mirror
/// at the place the program looks for it, so the instrument cannot be staged.
fn outside_files(inst: &Instrument, shelf_dir: &Path) -> Result<Vec<String>> {
    let own = normal(&inst.dir);
    let shelf_dir = normal(shelf_dir);
    let mut out = vec![];
    for e in inst.manifest["hash_files"].as_array().into_iter().flatten() {
        let e = e.as_str().unwrap_or("");
        let p = normal(Path::new(&inst.expand(e)));
        if p.starts_with(&own) {
            continue;
        }
        match p.strip_prefix(&shelf_dir) {
            Ok(rel) if rel.components().count() > 0 => out.push(rel.to_string_lossy().replace('\\', "/")),
            _ => bail!("{}'s hash_files names {e}, which is outside the instruments folder; staging copies only files inside it, so {} cannot be staged (it would run with a file the stage did not copy)", inst.name, inst.name),
        }
    }
    Ok(out)
}

/// Every `hash_files` entry of `inst` that lies in one of `dirs` (normalised), with that folder.
fn reaches_into(inst: &Instrument, dirs: &[PathBuf]) -> bool {
    inst.manifest["hash_files"].as_array().into_iter().flatten().any(|e| {
        let p = normal(Path::new(&inst.expand(e.as_str().unwrap_or(""))));
        dirs.iter().any(|d| p.starts_with(d))
    })
}

fn folder_name(inst: &Instrument) -> String {
    inst.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| inst.name.clone())
}

fn short(h: &str) -> &str {
    &h[..h.len().min(12)]
}

fn newer(a: &str, b: &str) -> Option<bool> {
    let (a, b) = (invntr_registry_core::manifest::parse_version(a)?, invntr_registry_core::manifest::parse_version(b)?);
    Some(a > b)
}

// ---- stage

/// One instrument of a staged group.
struct Member {
    name: String,
    /// The live folder's name: the mirror keeps it, so `{dir}/../<folder>/...` resolves there as
    /// it does on the shelf.
    folder: String,
    from_hash: String,
    from_version: String,
    /// Where the next version came from: the folder given, or the shelf (a dependent copied
    /// unchanged, rule 1's exception).
    source: Option<PathBuf>,
}

/// One case set of one member, run on the staged files.
#[derive(Default)]
struct Tally {
    passed: usize,
    of: usize,
    reports: Vec<Value>,
    runs: Vec<String>,
}

fn stage(lab: &Lab, name: &str, from: &Path, with: &[String], accept_loosened: bool) -> Result<Value> {
    let shelf = shelf(lab, true)?;
    let (live, _) = instrument::scan(&shelf.live);
    let Some(main) = live.iter().find(|i| i.name == name) else {
        return Err(instrument::find(&shelf.live, name).err().unwrap_or_else(|| anyhow::anyhow!("no instrument called {name}")));
    };
    let reg = lab.register()?;
    if let Some(n) = reg.entry(name).and_then(|e| e.get("next")) {
        bail!("{name} already has a registered upgrade to {} ({}); run invntr upgrade withdraw {name} first", n["version"].as_str().unwrap_or("?"), n["record"].as_str().unwrap_or("?"));
    }
    // Rule 1: stage only what is admitted now.
    if lab.admission(main)? != Admission::Admitted {
        bail!("{name} is not admitted for the files on disk; there is nothing to upgrade from. Run invntr admit {name} first");
    }
    let entry = reg.entry(name).cloned().unwrap_or_default();
    let (from_hash, from_version) = (entry["hash"].as_str().unwrap_or("").to_string(), entry["version"].as_str().unwrap_or("").to_string());

    let from = fs::canonicalize(from).with_context(|| format!("cannot find the folder {}", from.display()))?;
    let check_next = |dir: &Path, who: &str, was: &str| -> Result<()> {
        let next = Instrument::load(dir).with_context(|| format!("{} does not hold an instrument", dir.display()))?;
        if next.name != who {
            bail!("{} holds the instrument {}, not {who}", dir.display(), next.name);
        }
        match newer(&next.version(), was) {
            Some(true) => Ok(()),
            Some(false) => bail!("{who} {} is not newer than the admitted {was}; a planned upgrade only goes up. To go back, put the old files in place and run invntr admit {who}", next.version()),
            None => bail!("{who}: the versions {} and {was} are not both MAJOR.MINOR.PATCH, so which is newer cannot be told; a planned upgrade needs both", next.version()),
        }
    };
    check_next(&from, name, &from_version)?;

    // Dependents (rule 2): admitted instruments whose fingerprint reaches into a staged folder.
    let mut members = vec![Member { name: name.into(), folder: folder_name(main), from_hash: from_hash.clone(), from_version: from_version.clone(), source: Some(from.clone()) }];
    let mut not_admitted = vec![];
    loop {
        let dirs: Vec<PathBuf> = members.iter().map(|m| normal(&shelf.live.join(&m.folder))).collect();
        let mut added = false;
        for i in &live {
            if members.iter().any(|m| m.name == i.name) || not_admitted.contains(&i.name) || !reaches_into(i, &dirs) {
                continue;
            }
            if lab.admission(i)? != Admission::Admitted {
                not_admitted.push(i.name.clone());
                continue;
            }
            if reg.entry(&i.name).and_then(|e| e.get("next")).is_some() {
                bail!("{}'s fingerprint includes files of {name}, and {} already has a registered upgrade; run invntr upgrade withdraw {} first", i.name, i.name, i.name);
            }
            let e = reg.entry(&i.name).cloned().unwrap_or_default();
            let source = if with.contains(&i.name) {
                let dir = from.parent().context("the --from folder has no parent folder")?.join(folder_name(i));
                let dir = fs::canonicalize(&dir).with_context(|| format!("--with={}: its next version is taken from the folder beside --from, {}, which is not there", i.name, dir.display()))?;
                check_next(&dir, &i.name, e["version"].as_str().unwrap_or(""))?;
                Some(dir)
            } else {
                None
            };
            members.push(Member { name: i.name.clone(), folder: folder_name(i), from_hash: e["hash"].as_str().unwrap_or("").into(), from_version: e["version"].as_str().unwrap_or("").into(), source });
            added = true;
        }
        if !added {
            break;
        }
    }
    if let Some(w) = with.iter().find(|w| !members.iter().any(|m| &m.name == *w)) {
        bail!("--with={w}: {w} does not depend on {name} (its fingerprint names no file of a staged folder), so it is not staged with it");
    }

    let id = new_id()?;
    let mirror = mirror_dir(&shelf, &id)?;
    fs::create_dir(&mirror)?;
    let note = |state: &str| -> Result<()> {
        let v = json!({"id": id, "instrument": name, "group": members.iter().map(|m| &m.name).collect::<Vec<_>>(), "from": from, "time": now(), "state": state, "pid": std::process::id()});
        fs::write(mirror.join("stage.json"), serde_json::to_string_pretty(&v)?)?;
        Ok(())
    };
    note("staging")?;
    let result = stage_in(lab, &shelf, &mirror, &id, &members, accept_loosened, &not_admitted);
    match result {
        Ok(mut out) if out["registered"] == true => {
            // The admitted copy was needed only to check against; the next version stays.
            let _ = fs::remove_dir_all(mirror.join("from"));
            note("registered")?;
            out["staged"] = json!(id);
            Ok(out)
        }
        other => {
            delete_mirror(&shelf, &id)?;
            other
        }
    }
}

fn stage_in(lab: &Lab, shelf: &Shelf, mirror: &Path, id: &str, members: &[Member], accept_loosened: bool, not_admitted: &[String]) -> Result<Value> {
    let (from_root, next_root) = (mirror.join("from"), mirror.join("next"));
    fs::create_dir_all(&from_root)?;
    fs::create_dir_all(&next_root)?;
    let in_group = |rel: &str| members.iter().any(|m| rel.split('/').next() == Some(m.folder.as_str()));

    // 1. The admitted versions, copied once from the shelf (`from/`); each copy's fingerprint
    //    must be the admitted one, so the known answers it holds are the admitted version's.
    let mut from_files: Vec<Files> = vec![];
    for m in members {
        let live_dir = fs::canonicalize(shelf.live.join(&m.folder))?;
        let source_pkg = live_dir.join("Cargo.toml").is_file();
        from_files.push(copy_tree(&live_dir, &from_root.join(&m.folder), &|rel| !(source_pkg && rel.split('/').next() == Some("target")))?);
    }
    for m in members {
        let inst = Instrument::load(&from_root.join(&m.folder))?;
        for rel in outside_files(&inst, &from_root)? {
            if !in_group(&rel) && !from_root.join(&rel).exists() {
                copy_file(&shelf.live.join(&rel), &from_root.join(&rel))?;
            }
        }
    }
    let mut from_insts = vec![];
    for m in members {
        let inst = Instrument::load(&from_root.join(&m.folder))?;
        let h = inst.fingerprint().with_context(|| format!("{}: its admitted files could not be fingerprinted once copied", m.name))?.hash;
        if h != m.from_hash {
            bail!("{}'s files changed while they were copied for staging (the copy is {}, the admission {}); nothing was staged. Stage again once they stop changing", m.name, short(&h), short(&m.from_hash));
        }
        from_insts.push(inst);
    }

    // 2. The next versions (`next/`): the folders given, read once; a dependent not given is the
    //    admitted copy, unchanged. A source package arrives without `bin/` and `target/` and is
    //    always built here, so no program planted in the source folder is ever run.
    let mut next_files: Vec<Files> = vec![];
    for (k, m) in members.iter().enumerate() {
        let dest = next_root.join(&m.folder);
        let files = match &m.source {
            Some(src) => {
                // A look at the source folder only spares copying a package's `target/` (it can
                // be large). Whether the copy is a source package is decided from the copy itself:
                // then its `bin/` and `target/` are removed and it is always built here, so no
                // program that was in the source folder is ever run.
                let skip_target = src.join("Cargo.toml").is_file();
                let mut f = copy_tree(src, &dest, &|rel| !(skip_target && rel.split('/').next() == Some("target")))?;
                if f.contains_key("Cargo.toml") {
                    for d in ["bin", "target"] {
                        let p = dest.join(d);
                        if fs::symlink_metadata(&p).is_ok() {
                            fs::remove_dir_all(&p)?;
                        }
                    }
                    f = cargo::source_only(&f);
                }
                f
            }
            None => {
                let source_pkg = from_root.join(&m.folder).join("Cargo.toml").is_file();
                let f = copy_tree(&from_root.join(&m.folder), &dest, &|rel| !(source_pkg && rel.split('/').next() == Some("target")))?;
                debug_assert_eq!(f.len(), from_files[k].len());
                f
            }
        };
        next_files.push(files);
    }
    let mut builds = Map::new();
    let mut next_insts = vec![];
    for m in members {
        let inst = Instrument::load(&next_root.join(&m.folder))?;
        if inst.name != m.name {
            bail!("the copy of {} names itself {}; nothing was staged", m.name, inst.name);
        }
        // The version is checked again on the copy: the source folder was read before it was copied.
        if m.source.is_some() && newer(&inst.version(), &m.from_version) != Some(true) {
            bail!("{} {} (as copied) is not newer than the admitted {}; a planned upgrade only goes up. Nothing was staged", m.name, inst.version(), m.from_version);
        }
        for rel in outside_files(&inst, &next_root)? {
            if !in_group(&rel) && !next_root.join(&rel).exists() {
                // From the checked copy of the admitted files when it holds the file, else the shelf.
                let src = if from_root.join(&rel).is_file() { from_root.join(&rel) } else { shelf.live.join(&rel) };
                copy_file(&src, &next_root.join(&rel))?;
            }
        }
        next_insts.push(inst);
    }
    for (k, inst) in next_insts.iter().enumerate() {
        // A copy from the source folder has no `bin/`: always built. A dependent copied unchanged
        // keeps the admitted programs.
        if inst.is_source_package() && (members[k].source.is_some() || !inst.is_built()) {
            builds.insert(inst.name.clone(), crate::build::build(inst).with_context(|| format!("{} {} could not be built in staging; nothing was registered", inst.name, inst.version()))?);
        }
    }
    // The fingerprint of each copy, before anything runs (h0).
    let mut h0 = vec![];
    for inst in &next_insts {
        h0.push(inst.fingerprint().with_context(|| format!("{} {}: the staged copy cannot be fingerprinted", inst.name, inst.version()))?);
    }

    // 3. Grading, in the mirror: the staged runs read the mirror in place of the shelf, and the
    //    register is never touched (this is not `run::admit`).
    let staged_lab = Lab { root: lab.root.clone(), instruments: next_root.clone(), allow: None };
    let mut own = vec![];
    let mut current = vec![];
    for (k, inst) in next_insts.iter().enumerate() {
        let cases = inst.manifest["selftest"].as_array().cloned().unwrap_or_default();
        own.push(grade(&staged_lab, inst, &cases, &h0[k].hash, id, true)?);
        let old = from_insts[k].manifest["selftest"].as_array().cloned().unwrap_or_default();
        current.push(if old == cases { None } else { Some(grade(&staged_lab, inst, &old, &h0[k].hash, id, false)?) });
    }
    // 4. The copies again: they must still be what ran (a check at the two ends; see the module note).
    let mut moved = vec![];
    for (k, inst) in next_insts.iter().enumerate() {
        match inst.fingerprint() {
            Ok(f) if f.hash == h0[k].hash => {}
            Ok(f) => moved.push(format!("{} (from {} to {})", inst.name, short(&h0[k].hash), short(&f.hash))),
            Err(e) => moved.push(format!("{} ({e:#})", inst.name)),
        }
    }
    // 5. The loosening check: registry-core's diff, as the registry runs it at submit.
    let mut loosens: Vec<Vec<String>> = vec![];
    let mut diffs = vec![];
    for (k, m) in members.iter().enumerate() {
        if m.source.is_none() {
            loosens.push(vec![]);
            diffs.push(Value::Null);
            continue;
        }
        let (d, _) = invntr_registry_core::diff::packages(&cargo::source_only(&from_files[k]), &from_insts[k].manifest, &cargo::source_only(&next_files[k]), &next_insts[k].manifest);
        loosens.push(d["loosened_reasons"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(String::from)).collect());
        diffs.push(d);
    }

    // 6. The verdict.
    let main_next = next_insts[0].version();
    let mut errors = vec![];
    let mut overridable = vec![];
    let mut member_out = vec![];
    for (k, m) in members.iter().enumerate() {
        let inst = &next_insts[k];
        let (o, c) = (&own[k], &current[k]);
        let label = format!("{} {}", m.name, inst.version());
        if m.source.is_none() {
            // A dependent copied unchanged: its own cases are the current version's.
            if o.passed < o.of {
                errors.push(format!("{}'s fingerprint includes {}'s files; {} failed {} of {} known answers against {} {main_next}. Stage both: --with={} and {}'s next version", m.name, members[0].name, m.name, o.of - o.passed, o.of, members[0].name, m.name, m.name));
            }
        } else {
            let cur_failed = c.as_ref().map_or(0, |c| c.of - c.passed);
            let total = o.of + c.as_ref().map_or(0, |c| c.of);
            let failed = (o.of - o.passed) + cur_failed;
            let cur_words = match c {
                Some(c) => format!("{}'s: {} of {} passed", m.from_version, c.passed, c.of),
                None => format!("{}'s are the same cases", m.from_version),
            };
            let line = format!("{label} failed {failed} of {total} known answers in staging (its own: {} of {} passed; {cur_words}); nothing was registered and {} stays admitted", o.passed, o.of, m.from_version);
            if o.passed < o.of || o.of == 0 {
                errors.push(if o.of == 0 { format!("{label} has no known answers it can be graded on: {}; nothing was registered and {} stays admitted", o.reports.first().and_then(|r| r["error"].as_str()).unwrap_or("no selftest cases"), m.from_version) } else { line });
            } else if cur_failed > 0 {
                overridable.push(line);
            }
            if !loosens[k].is_empty() {
                overridable.push(format!("{label} loosens its known answers: {}. Nothing was registered and {} stays admitted", loosens[k].join("; "), m.from_version));
            }
        }
        member_out.push(json!({
            "instrument": m.name, "from_version": m.from_version, "from_hash": m.from_hash,
            "version": inst.version(), "hash": h0[k].hash, "source_hash": h0[k].source_hash,
            "copied_unchanged": m.source.is_none(),
            "own_cases": {"passed": o.passed, "of": o.of, "cases": o.reports},
            "current_cases": match c { Some(c) => json!({"passed": c.passed, "of": c.of, "cases": c.reports}), None => json!("the same cases as its own") },
            "loosens": loosens[k], "diff": diffs[k],
        }));
    }
    if !moved.is_empty() {
        errors.push(format!("the staged files changed while they were graded: {}; nothing was registered. Stage again", moved.join(", ")));
    }
    let mut out = json!({"instrument": members[0].name, "registered": false, "group": members.iter().map(|m| &m.name).collect::<Vec<_>>(), "members": member_out});
    if !not_admitted.is_empty() {
        out["not_staged"] = json!(not_admitted.iter().map(|n| format!("{n} reaches into a staged folder but is not admitted here, so it was not staged with it")).collect::<Vec<_>>());
    }
    if !builds.is_empty() {
        out["builds"] = Value::Object(builds);
    }
    if !errors.is_empty() || (!overridable.is_empty() && !accept_loosened) {
        let mut all = errors.clone();
        all.extend(overridable.iter().cloned());
        out["error"] = json!(all.join(". "));
        if errors.is_empty() {
            out["hint"] = json!("pass --accept-loosened to register it anyway (a corrected known answer or a changed input schema); the reasons are then kept in its registration");
        }
        return Ok(out);
    }

    // 7. Register: under the register's lock, the admissions are read again and must still be the
    //    ones staged from, with no `next`; then the journal record, then `next`. A failure here
    //    writes nothing.
    let record = lab.next_id()?;
    let accepted: Vec<String> = if accept_loosened { overridable.clone() } else { vec![] };
    let rec = json!({
        "id": record, "kind": "upgrade", "step": "registered", "time": now(), "instrument": members[0].name,
        "group": members.iter().map(|m| &m.name).collect::<Vec<_>>(), "staged": id,
        "from_hash": members[0].from_hash, "to_hash": h0[0].hash, "from_version": members[0].from_version, "to_version": next_insts[0].version(),
        "members": members.iter().enumerate().map(|(k, m)| json!({"instrument": m.name, "from_hash": m.from_hash, "to_hash": h0[k].hash, "from_version": m.from_version, "to_version": next_insts[k].version()})).collect::<Vec<_>>(),
        "selftest_runs": own.iter().chain(current.iter().flatten()).flat_map(|t| t.runs.clone()).collect::<Vec<_>>(),
        "loosens": accepted,
    });
    let group: Vec<&String> = members.iter().map(|m| &m.name).collect();
    let written = lab.update_admissions(|adm| -> std::result::Result<(), String> {
        for m in members {
            let e = adm.get(&m.name);
            if e.and_then(|e| e["hash"].as_str()) != Some(m.from_hash.as_str()) {
                return Err(format!("{}'s admission changed while it was staged (an invntr admit ran); nothing was registered. Stage again", m.name));
            }
            if e.is_some_and(|e| e.get("next").is_some()) {
                return Err(format!("{} got a registered upgrade while this one was staged; nothing was registered", m.name));
            }
        }
        lab.append(&rec).map_err(|e| format!("the journal record could not be written ({e:#}); nothing was registered"))?;
        for (k, m) in members.iter().enumerate() {
            let source = match &m.source {
                Some(p) => json!({"kind": "folder", "path": p, "tree_hash": h0[k].source_hash}),
                None => json!({"kind": "shelf", "note": "copied unchanged from the shelf: its fingerprint moves with the program it covers"}),
            };
            let n = json!({
                "hash": h0[k].hash, "source_hash": h0[k].source_hash, "version": next_insts[k].version(),
                "from_hash": m.from_hash, "from_version": m.from_version, "group": group,
                "stage": id, "staged": next_root.join(&m.folder), "record": record,
                "selftest_runs": own[k].runs.iter().chain(current[k].iter().flat_map(|c| c.runs.iter())).collect::<Vec<_>>(),
                "cases": own[k].of, "old_cases_passed": current[k].as_ref().map_or(own[k].passed, |c| c.passed),
                "loosens": if accept_loosened { loosens[k].clone() } else { vec![] }, "source": source,
            });
            if let Some(Value::Object(e)) = adm.get_mut(&m.name) {
                e.insert("next".into(), n);
            }
        }
        Ok(())
    })?;
    if let Err(e) = written {
        out["error"] = json!(e);
        return Ok(out);
    }
    out["registered"] = json!(true);
    out["record"] = json!(record);
    if !accepted.is_empty() {
        out["accepted"] = json!(accepted);
    }
    out["note"] = json!(format!("{} {} is staged; {} {} stays admitted and keeps running until it is switched (invntr upgrade switch is plan step 9, not built yet)", members[0].name, next_insts[0].version(), members[0].name, members[0].from_version));
    Ok(out)
}

/// Runs `cases` on the staged copy and grades each, as `invntr admit` does, without touching the
/// register. A case that ran on files other than the copy's fingerprint (`h0`) fails.
fn grade(lab: &Lab, inst: &Instrument, cases: &[Value], h0: &str, id: &str, own: bool) -> Result<Tally> {
    let mut t = Tally::default();
    if own {
        // The rules `invntr admit` applies before it runs anything (registry-core's `cases`).
        let plain = |c: &Value| c.as_object().is_none_or(|o| !o.keys().any(|k| k.starts_with("expect_")));
        let why = if cases.is_empty() {
            Some("it has no selftest cases; an instrument without a known answer is never admitted".to_string())
        } else if let Some(c) = cases.iter().find(|c| plain(c) && !invntr_registry_core::cases::has_readings(c)) {
            Some(format!("selftest case {} has no \"expect\"", c["name"]))
        } else {
            invntr_registry_core::cases::check(cases, &|_, c| format!("selftest case {}", c["name"])).err().map(|e| e.error)
        };
        if let Some(why) = why {
            t.reports.push(json!({"error": why}));
            return Ok(t);
        }
    }
    for case in cases {
        let name = case["name"].as_str().unwrap_or("case");
        let rec = run::execute(lab, inst, &case["inputs"], Plan { kind: STAGED_SELFTEST, gate: false, upgrade: Some(id.to_string()), ..Default::default() }).with_context(|| format!("{}: staged selftest case {name} could not run; nothing was registered", inst.name))?;
        let (mut pass, checks) = run::grade(case, &rec);
        let elsewhere = rec["instrument_hash"].as_str() != Some(h0);
        pass &= !elsewhere;
        let mut rep = json!({"case": name, "run": rec["id"], "pass": pass, "checks": checks});
        if rec["status"] != "ok" {
            rep["error"] = rec["error"].clone();
        } else if elsewhere {
            rep["error"] = json!("this case ran on files other than the staged copy");
        }
        t.of += 1;
        t.passed += pass as usize;
        t.runs.extend(rec["id"].as_str().map(String::from));
        t.reports.push(rep);
    }
    Ok(t)
}

// ---- status and withdraw

/// What is staged in this lab, one line per instrument with a `next`, and any mirror no `next`
/// points at (left by a stage that was stopped, or whose `next` an `invntr admit` rewrote away).
fn status(lab: &Lab, only: Option<&str>) -> Result<Value> {
    let shelf = shelf(lab, false)?;
    let reg = lab.register()?;
    let journal = lab.journal()?;
    let (live, _) = instrument::scan(&shelf.live);
    let mut names: Vec<String> = live.iter().map(|i| i.name.clone()).filter(|n| reg.entry(n).and_then(|e| e.get("next")).is_some()).collect();
    if let Some(o) = only {
        if !live.iter().any(|i| i.name == o) {
            instrument::find(&shelf.live, o)?;
        }
        names.retain(|n| n == o);
    }
    let mut referenced = vec![];
    let mut out = vec![];
    for n in &names {
        let e = reg.entry(n).cloned().unwrap_or_default();
        let next = &e["next"];
        let mut problems = vec![];
        if e["hash"] != next["from_hash"] {
            problems.push(format!("{n}'s registration was made for {} ({}); this lab has {} admitted now. Withdraw it and stage again", next["from_version"].as_str().unwrap_or("?"), short(next["from_hash"].as_str().unwrap_or("")), e["version"].as_str().unwrap_or("?")));
        }
        let registered = journal.iter().any(|r| r["kind"] == "upgrade" && r["step"] == "registered" && r["id"] == next["record"] && r["staged"] == next["stage"] && r["members"].as_array().is_some_and(|ms| ms.iter().any(|m| m["instrument"] == n.as_str() && m["to_hash"] == next["hash"] && m["from_hash"] == next["from_hash"])));
        if !registered {
            problems.push(format!("{n}'s next version has no registered record in the journal; it was not made by invntr upgrade stage. Withdraw it and stage again"));
        }
        let id = next["stage"].as_str().unwrap_or("");
        referenced.push(id.to_string());
        for g in next["group"].as_array().into_iter().flatten().filter_map(|g| g.as_str()) {
            if g != n && reg.entry(g).and_then(|e| e.get("next")).map(|x| &x["stage"]) != Some(&next["stage"]) {
                problems.push(format!("{n} was staged together with {g}, and {g} no longer holds that registration (an invntr admit of {g} removes it); withdraw {n} and stage again"));
            }
        }
        let staged_ok = match mirror_dir(&shelf, id) {
            Ok(m) => {
                let folder = Path::new(next["staged"].as_str().unwrap_or("")).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                match Instrument::load(&m.join("next").join(&folder)).and_then(|i| i.fingerprint()) {
                    Ok(f) if f.hash == next["hash"].as_str().unwrap_or("") => true,
                    Ok(f) => {
                        problems.push(format!("the staged files of {n} no longer match what passed its known answers (now {}); withdraw and stage again", short(&f.hash)));
                        false
                    }
                    Err(err) => {
                        problems.push(format!("the staged files of {n} cannot be read ({err:#}); withdraw and stage again"));
                        false
                    }
                }
            }
            Err(err) => {
                problems.push(format!("{err:#}"));
                false
            }
        };
        let live_now = live.iter().find(|i| &i.name == n).map(|i| lab.admission(i)).transpose()?;
        out.push(json!({
            "instrument": n, "admitted": {"version": e["version"], "hash": e["hash"], "files_on_disk": live_now.map(|a| if a == Admission::Admitted { "admitted" } else { "changed since admitted" })},
            "next": {"version": next["version"], "hash": next["hash"], "group": next["group"], "record": next["record"], "stage": id, "staged": next["staged"], "cases": next["cases"], "old_cases_passed": next["old_cases_passed"], "loosens": next["loosens"], "source": next["source"], "staged_files_unchanged": staged_ok},
            "ready": problems.is_empty(), "problems": problems,
        }));
    }
    // Mirrors nothing points at.
    let mut left = vec![];
    for d in fs::read_dir(&shelf.root).into_iter().flatten().flatten() {
        let id = d.file_name().to_string_lossy().to_string();
        if mirror_dir(&shelf, &id).is_err() || referenced.contains(&id) || reg_points_at(&reg, &live, &id) {
            continue;
        }
        let note: Value = fs::read_to_string(d.path().join("stage.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        if only.is_some_and(|o| note["instrument"] != o) {
            continue;
        }
        let why = if note["state"] == "registered" { "its registration is gone from admissions.json (an invntr admit rewrites the entry without it, an older kernel's too)" } else { "a stage that did not finish (stopped or killed while it ran)" };
        left.push(json!({"stage": id, "instrument": note["instrument"], "group": note["group"], "time": note["time"], "left_over": why, "hint": format!("invntr upgrade withdraw {} deletes it", note["instrument"].as_str().unwrap_or("<name>"))}));
    }
    Ok(json!({"staged": out, "left_over": left, "folder": shelf.root, "note": "the gate never reads next: every run uses the admitted files until a switch (plan step 9, not built yet)"}))
}

fn reg_points_at(reg: &crate::lab::Register, live: &[Instrument], id: &str) -> bool {
    live.iter().any(|i| reg.entry(&i.name).and_then(|e| e.get("next")).is_some_and(|n| n["stage"] == id))
}

/// Removes `next` from every member of the group, journals `withdrawn`, deletes the mirror. With
/// no `next`, deletes the mirrors left over for that instrument, if any.
fn withdraw(lab: &Lab, name: &str) -> Result<Value> {
    let shelf = shelf(lab, false)?;
    let reg = lab.register()?;
    let Some(next) = reg.entry(name).and_then(|e| e.get("next")).cloned() else {
        // Left-over mirrors of this instrument.
        let mut gone = vec![];
        let (live, _) = instrument::scan(&shelf.live);
        for d in fs::read_dir(&shelf.root).into_iter().flatten().flatten() {
            let id = d.file_name().to_string_lossy().to_string();
            if mirror_dir(&shelf, &id).is_err() || reg_points_at(&reg, &live, &id) {
                continue;
            }
            let note: Value = fs::read_to_string(d.path().join("stage.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            if note["instrument"] == name && delete_mirror(&shelf, &id)? {
                gone.push(id);
            }
        }
        if gone.is_empty() {
            bail!("{name} has no registered upgrade, and no staged copy of it is left over; there is nothing to withdraw");
        }
        return Ok(json!({"instrument": name, "withdrawn": false, "deleted_left_over": gone}));
    };
    let stage = next.get("stage").cloned().unwrap_or(Value::Null);
    let id = stage.as_str().unwrap_or("").to_string();
    let record = lab.next_id()?;
    let group: Vec<String> = next["group"].as_array().into_iter().flatten().filter_map(|g| g.as_str().map(String::from)).collect();
    let rec = json!({"id": record, "kind": "upgrade", "step": "withdrawn", "time": now(), "instrument": name, "group": group, "staged": id,
                     "from_hash": next["from_hash"], "to_hash": next["hash"], "from_version": next["from_version"], "to_version": next["version"], "registered": next["record"]});
    let done = lab.update_admissions(|adm| -> std::result::Result<Vec<String>, String> {
        // Read again under the lock: the same registration must still be there.
        if adm.get(name).and_then(|e| e.get("next")).map(|n| n.get("stage").cloned().unwrap_or(Value::Null)) != Some(stage.clone()) {
            return Err(format!("{name}'s registration changed while it was withdrawn; run invntr upgrade status"));
        }
        lab.append(&rec).map_err(|e| format!("the journal record could not be written ({e:#}); nothing was withdrawn"))?;
        let mut cleared = vec![];
        for (n, e) in adm.iter_mut() {
            // The group shares a stage id; a `next` with none (not made by stage) is this one only.
            let same = e.get("next").is_some_and(|x| if stage.is_null() { n == name } else { x.get("stage") == Some(&stage) });
            if same {
                if let Some(o) = e.as_object_mut() {
                    o.remove("next");
                    cleared.push(n.clone());
                }
            }
        }
        Ok(cleared)
    })?;
    let cleared = done.map_err(|e| anyhow::anyhow!(e))?;
    let deleted = match mirror_dir(&shelf, &id) {
        Ok(_) => delete_mirror(&shelf, &id)?,
        Err(_) => false,
    };
    Ok(json!({"instrument": name, "withdrawn": true, "record": record, "cleared": cleared, "deleted_mirror": deleted, "version": next["version"], "stays_admitted": reg.entry(name).map(|e| e["version"].clone())}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_lab(tag: &str) -> Lab {
        let base = std::env::temp_dir().join(format!("invntr-upgrade-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("lab")).unwrap();
        fs::create_dir_all(base.join("instruments")).unwrap();
        Lab::open(base.join("lab"), base.join("instruments")).unwrap()
    }

    fn put(dir: &Path, version: &str, k: i64, expect: i64) {
        fs::create_dir_all(dir).unwrap();
        let m = json!({"name": "scale", "version": version, "summary": "y = k x", "command": ["python3", "{dir}/run.py"],
            "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}}},
            "selftest": [{"name": "two times three", "inputs": {"x": 3}, "expect": {"y": {"value": expect, "rel_tol": 1e-9}}}]});
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
        fs::write(dir.join("run.py"), format!("import json\nr = json.load(open('request.json'))['inputs']\njson.dump({{'values': {{'y': {k} * r['x']}}}}, open('result.json', 'w'))\n")).unwrap();
    }

    #[test]
    fn normal_works_out_dots_by_text() {
        assert_eq!(normal(Path::new("/a/b/drawing/../solid/./bin/x")), PathBuf::from("/a/b/solid/bin/x"));
    }

    #[test]
    fn a_mirror_is_found_by_its_id_only() {
        let lab = temp_lab("ids");
        let s = shelf(&lab, true).unwrap();
        assert!(mirror_dir(&s, "u0123456789abcdef").is_ok());
        for bad in ["../instruments", "u0123", "u0123456789ABCDEF", "x0123456789abcdef", "u0123456789abcde/"] {
            assert!(mirror_dir(&s, bad).is_err(), "{bad}");
        }
        assert!(s.root.join(".gitignore").is_file());
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_source_folder_stops_the_copy() {
        let lab = temp_lab("link");
        let src = lab.root.parent().unwrap().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "a").unwrap();
        std::os::unix::fs::symlink(src.join("a.txt"), src.join("b.txt")).unwrap();
        let err = copy_tree(&src, &lab.root.parent().unwrap().join("dest"), &|_| true).unwrap_err();
        assert!(format!("{err:#}").contains("symbolic link"), "{err:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Case D by construction: a next version that fails its known answers writes nothing to the
    /// register (the file is byte for byte the same) and the admitted version keeps running; one
    /// that passes gets a `next` the gate ignores.
    #[test]
    fn a_failing_next_leaves_the_admission_alone_and_a_passing_one_is_ignored_by_the_gate() {
        let lab = temp_lab("cased");
        put(&lab.instruments.join("scale"), "1.0.0", 2, 6);
        let live = instrument::find(&lab.instruments, "scale").unwrap();
        assert_eq!(run::admit(&lab, &live).unwrap()["admitted"], true);
        let before = fs::read(lab.root.join("admissions.json")).unwrap();
        let next = lab.root.parent().unwrap().join("next");
        put(&next, "1.0.1", 3, 6); // y = 3x: its own known answer (6) fails
        let out = stage(&lab, "scale", &next, &[], false).unwrap();
        assert_eq!(out["registered"], false, "{out}");
        assert!(out["error"].as_str().unwrap().starts_with("scale 1.0.1 failed 1 of 1 known answers in staging (its own: 0 of 1 passed; 1.0.0's are the same cases); nothing was registered and 1.0.0 stays admitted"), "{out}");
        assert_eq!(fs::read(lab.root.join("admissions.json")).unwrap(), before, "the register is untouched");
        let s = shelf(&lab, false).unwrap();
        assert_eq!(fs::read_dir(&s.root).unwrap().flatten().filter(|e| e.file_name() != ".gitignore").count(), 0, "the mirror is deleted");
        let rec = run::execute(&lab, &live, &json!({"x": 3}), Plan::default()).unwrap();
        assert_eq!((rec["status"].as_str(), rec["values"]["y"].as_f64()), (Some("ok"), Some(6.0)));

        put(&next, "1.0.1", 2, 6); // passes
        fs::write(next.join("NOTES.md"), "1.0.1").unwrap();
        let out = stage(&lab, "scale", &next, &[], false).unwrap();
        assert_eq!(out["registered"], true, "{out}");
        let reg = lab.register().unwrap();
        assert_eq!(reg.entry("scale").unwrap()["next"]["version"], "1.0.1");
        assert_eq!(lab.admission(&live).unwrap(), Admission::Admitted, "the gate reads hash, never next");
        let rec = run::execute(&lab, &live, &json!({"x": 3}), Plan::default()).unwrap();
        assert_eq!(rec["version"], "1.0.0");
        let staged: Vec<Value> = lab.journal().unwrap().into_iter().filter(|r| r["kind"] == STAGED_SELFTEST).collect();
        assert!(staged.iter().all(|r| r["upgrade"].is_string()), "staged runs name their mirror");
        let w = withdraw(&lab, "scale").unwrap();
        assert_eq!(w["withdrawn"], true);
        assert!(lab.register().unwrap().entry("scale").unwrap().get("next").is_none());
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }
}
