//! Turn one of the lab's compiled instruments into a self-contained source package, the way
//! `cargo package` prepares a crate for crates.io.
//!
//! In the lab, compiled instruments are built from shared workspaces under `packs/` (many
//! instruments per crate, local libraries shared by path). A registry package must carry its own
//! source, so this copies:
//!
//! - the crate that makes the instrument's program, with only that one program (`[[bin]]`), at the
//!   top of the package, next to the instrument's own files (`instrument.json`, ...);
//! - every local library it depends on, under `deps/<crate name>/`, library code only;
//! - the workspace's `Cargo.lock`, trimmed to what this package uses.
//!
//! Workspace-inherited settings (`version.workspace = true`, `{ workspace = true }` dependencies)
//! are written out in full, `path` dependencies are pointed at `deps/`, and tests, examples,
//! benches, dev-dependencies and other programs are left out. The lab's own folders are not
//! touched: its admissions, journal and site stay as they are.

use anyhow::{bail, Context, Result};
use invntr_registry_core::{cargo::built_program, fingerprint::skipped};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use toml_edit::{value, Array, DocumentMut, Item, Table};

/// Where a lab instrument's program comes from in `packs/`.
struct Owner {
    program: String,
    manifest: PathBuf,
    bin_src: PathBuf,
    other_bins: Vec<PathBuf>,
    workspace_root: PathBuf,
}

/// A crate the package carries.
struct Crate {
    dir: PathBuf,
    name: String,
    doc: DocumentMut,
    /// The workspace it inherits from (its own folder when it is one).
    root: Option<(PathBuf, DocumentMut)>,
}

/// Export the instrument in `inst_dir` to `out` (a new folder named after the instrument).
pub fn export(inst_dir: &Path, packs: &Path, out: &Path) -> Result<Value> {
    let m: Value = serde_json::from_slice(&crate::lab::read_regular(&inst_dir.join("instrument.json")).context("no instrument.json")?)?;
    let name = m["name"].as_str().context("instrument.json has no name")?;
    let cmd0 = m["command"][0].as_str().unwrap_or("");
    let Some(program) = built_program(cmd0) else {
        bail!("{name} runs {cmd0}, not a program built from Rust ({{dir}}/bin/<program>); nothing to export");
    };
    let owner = find_owner(packs, program)?;
    if out.exists() {
        bail!("{} already exists", out.display());
    }

    // The crates: the owner and, transitively, every local library it uses.
    let mut crates: BTreeMap<PathBuf, Crate> = BTreeMap::new();
    let owner_dir = owner.manifest.parent().unwrap().to_path_buf();
    let mut todo = vec![owner_dir.clone()];
    while let Some(dir) = todo.pop() {
        if crates.contains_key(&dir) {
            continue;
        }
        let c = load_crate(&dir)?;
        for dep in local_deps(&c)? {
            todo.push(dep);
        }
        crates.insert(dir, c);
    }
    let place = |dir: &Path| -> PathBuf {
        if dir == owner_dir {
            PathBuf::new()
        } else {
            PathBuf::from("deps").join(&crates[dir].name)
        }
    };
    let mut names = BTreeSet::new();
    for c in crates.values() {
        if !names.insert(c.name.clone()) {
            bail!("two local libraries are both called {}", c.name);
        }
    }

    let staging = out.with_extension("partial");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let mut copied = 0usize;

    // The instrument's own files: its manifest and the data its program reads. Never its built
    // program, and never what a compiled instrument does not run: leftover scripts (*.py, *.sh)
    // and working notes (NOTES.md) stay in the lab.
    let mut left_out = vec![];
    for rel in walk(inst_dir)? {
        if rel.starts_with("bin") {
            continue;
        }
        let r = rel.to_string_lossy();
        let script = r.ends_with(".py") || r.ends_with(".sh");
        if (script && !m["command"].to_string().contains(&*r)) || rel.file_name().is_some_and(|n| n == "NOTES.md") {
            left_out.push(r.to_string());
            continue;
        }
        copy(&inst_dir.join(&rel), &staging.join(&rel))?;
        copied += 1;
    }

    for (dir, c) in &crates {
        let at = staging.join(place(dir));
        let is_owner = *dir == owner_dir;
        let doc = rewrite(c, is_owner, &owner, &|d: &Path| relative(&place(dir), &place(d)))?;
        let toml = at.join("Cargo.toml");
        if toml.exists() {
            bail!("{} would be overwritten: the instrument folder has a Cargo.toml of its own", toml.display());
        }
        fs::create_dir_all(&at)?;
        fs::write(&toml, doc.to_string())?;
        for rel in crate_files(c, is_owner, &owner)? {
            let to = at.join(&rel);
            if to.exists() {
                bail!("{} is both an instrument file and crate source", to.display());
            }
            copy(&dir.join(&rel), &to)?;
            copied += 1;
        }
        if let Some(src_lic) = resolve_license_file(c) {
            let dst_lic = at.join("LICENSE");
            if !dst_lic.exists() {
                copy(&src_lic, &dst_lic)?;
                copied += 1;
            }
        }
    }

    // The lock file: the workspace's, trimmed by cargo to what this package uses.
    let lock = owner.workspace_root.join("Cargo.lock");
    if lock.is_file() {
        fs::copy(&lock, staging.join("Cargo.lock"))?;
    }
    let meta = |extra: &[&str]| Command::new("cargo").args(["metadata", "--format-version", "1"]).args(extra).arg("--manifest-path").arg(staging.join("Cargo.toml")).output();
    let o = meta(&["--offline"])?;
    if !o.status.success() {
        let o = meta(&[])?;
        if !o.status.success() {
            bail!("cargo could not read the exported package:\n{}", String::from_utf8_lossy(&o.stderr));
        }
    }
    let o = meta(&["--locked", "--offline"])?;
    if !o.status.success() {
        bail!("the exported package's Cargo.lock is not complete:\n{}", String::from_utf8_lossy(&o.stderr));
    }

    fs::rename(&staging, out)?;
    Ok(json!({
        "exported": name, "folder": out, "program": program,
        "from": owner.manifest, "crates": crates.values().map(|c| c.name.clone()).collect::<Vec<_>>(), "files": copied + 1 + crates.len(), "left_out": left_out,
    }))
}

/// The crate in `packs/*` with a `[[bin]]` called `program`, found with `cargo metadata`.
fn find_owner(packs: &Path, program: &str) -> Result<Owner> {
    let mut roots: Vec<PathBuf> = fs::read_dir(packs).with_context(|| format!("no packs folder at {}", packs.display()))?.flatten().map(|e| e.path().join("Cargo.toml")).filter(|p| p.is_file()).collect();
    roots.sort();
    for root in roots {
        let o = Command::new("cargo").args(["metadata", "--format-version", "1", "--no-deps", "--offline", "--manifest-path"]).arg(&root).output()?;
        if !o.status.success() {
            continue;
        }
        let meta: Value = serde_json::from_slice(&o.stdout)?;
        for pkg in meta["packages"].as_array().into_iter().flatten() {
            let bins: Vec<&Value> = pkg["targets"].as_array().into_iter().flatten().filter(|t| t["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == "bin"))).collect();
            if let Some(b) = bins.iter().find(|t| t["name"] == program) {
                return Ok(Owner {
                    program: program.to_string(),
                    manifest: PathBuf::from(pkg["manifest_path"].as_str().unwrap()),
                    bin_src: PathBuf::from(b["src_path"].as_str().unwrap()),
                    other_bins: bins.iter().filter(|t| t["name"] != program).map(|t| PathBuf::from(t["src_path"].as_str().unwrap())).collect(),
                    workspace_root: PathBuf::from(meta["workspace_root"].as_str().unwrap()),
                });
            }
        }
    }
    bail!("no crate under {} makes a program called {program}", packs.display())
}

fn load_crate(dir: &Path) -> Result<Crate> {
    let path = dir.join("Cargo.toml");
    let doc: DocumentMut = fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?.parse().with_context(|| format!("{} is not valid TOML", path.display()))?;
    let name = doc["package"]["name"].as_str().with_context(|| format!("{} has no [package] name", path.display()))?.to_string();
    let mut root = None;
    for anc in dir.ancestors() {
        let p = anc.join("Cargo.toml");
        if let Ok(t) = fs::read_to_string(&p) {
            let d: DocumentMut = t.parse().with_context(|| format!("{} is not valid TOML", p.display()))?;
            if d.get("workspace").is_some() {
                root = Some((anc.to_path_buf(), d));
                break;
            }
        }
    }
    Ok(Crate { dir: dir.to_path_buf(), name, doc, root })
}

/// The dependency tables a crate builds with (not dev-dependencies).
fn dep_tables(doc: &DocumentMut) -> Vec<Vec<String>> {
    let mut out = vec![vec!["dependencies".to_string()], vec!["build-dependencies".to_string()]];
    if let Some(t) = doc.get("target").and_then(Item::as_table) {
        for (cfg, _) in t.iter() {
            out.push(vec!["target".into(), cfg.into(), "dependencies".into()]);
            out.push(vec!["target".into(), cfg.into(), "build-dependencies".into()]);
        }
    }
    out
}

fn table_at<'a>(doc: &'a DocumentMut, path: &[String]) -> Option<&'a Table> {
    let mut it: &Item = doc.as_item();
    for p in path {
        it = it.get(p)?;
    }
    it.as_table()
}

/// A dependency written out in full: workspace inheritance resolved, `path` made absolute.
fn resolve_dep(c: &Crate, key: &str, item: &Item) -> Result<(Table, Option<PathBuf>)> {
    let mut t;
    let mut base = c.dir.clone();
    let own = to_table(item);
    if own.get("workspace").and_then(Item::as_bool) == Some(true) {
        let (rdir, rdoc) = c.root.as_ref().with_context(|| format!("{}: {key} inherits from a workspace that cannot be found", c.name))?;
        let wd = rdoc.get("workspace").and_then(|w| w.get("dependencies")).and_then(|d| d.get(key)).with_context(|| format!("{}: {key} is not in the workspace's dependencies", c.name))?;
        t = to_table(wd);
        base = rdir.clone();
        for (k, v) in own.iter() {
            match k {
                "workspace" => {}
                "features" => {
                    let mut all: BTreeSet<String> = t.get("features").and_then(Item::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                    all.extend(v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)));
                    t.insert("features", value(all.into_iter().collect::<Array>()));
                }
                _ => {
                    t.insert(k, v.clone());
                }
            }
        }
    } else {
        t = own;
    }
    let path = t.get("path").and_then(Item::as_str).map(|p| normalize(&base.join(p)));
    Ok((t, path))
}

fn to_table(item: &Item) -> Table {
    match item {
        Item::Value(toml_edit::Value::String(v)) => {
            let mut t = Table::new();
            t.insert("version", value(v.value().clone()));
            t
        }
        Item::Value(toml_edit::Value::InlineTable(it)) => it.clone().into_table(),
        Item::Table(t) => t.clone(),
        _ => Table::new(),
    }
}

fn local_deps(c: &Crate) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for tp in dep_tables(&c.doc) {
        if let Some(t) = table_at(&c.doc, &tp) {
            for (k, item) in t.iter() {
                if let (_, Some(p)) = resolve_dep(c, k, item)? {
                    out.push(p);
                }
            }
        }
    }
    Ok(out)
}

fn resolve_license_file(c: &Crate) -> Option<PathBuf> {
    let pkg = c.doc.get("package")?.as_table_like()?;
    let item = pkg.get("license-file")?;
    if item.get("workspace").and_then(Item::as_bool) == Some(true) {
        let (root_dir, root_doc) = c.root.as_ref()?;
        let rel = root_doc.get("workspace")?.get("package")?.get("license-file")?.as_str()?;
        let p = root_dir.join(rel);
        return p.is_file().then_some(p);
    }
    let rel = item.as_str()?;
    let p = c.dir.join(rel);
    p.is_file().then_some(p)
}

/// The crate's Cargo.toml as the package carries it.
fn rewrite(c: &Crate, is_owner: bool, owner: &Owner, rel_to: &dyn Fn(&Path) -> PathBuf) -> Result<DocumentMut> {
    let mut doc = c.doc.clone();
    // [package]: inherited fields written out; nothing that points outside.
    let wsp = c.root.as_ref().and_then(|(_, d)| d.get("workspace").and_then(|w| w.get("package")).and_then(Item::as_table).cloned());
    if let Some(pkg) = doc.get_mut("package").and_then(Item::as_table_like_mut) {
        let keys: Vec<String> = pkg.iter().map(|(k, _)| k.to_string()).collect();
        for k in keys {
            let inherited = pkg.get(&k).and_then(|v| v.get("workspace")).and_then(Item::as_bool) == Some(true);
            if matches!(k.as_str(), "workspace" | "readme") {
                pkg.remove(&k);
                continue;
            }
            if k == "license-file" {
                if resolve_license_file(c).is_some() {
                    pkg.insert("license-file", value("LICENSE"));
                } else {
                    pkg.remove(&k);
                }
                continue;
            }
            if inherited {
                match wsp.as_ref().and_then(|w| w.get(&k)) {
                    Some(v) => {
                        pkg.insert(&k, v.clone());
                    }
                    None => bail!("{}: {k} inherits from the workspace, which does not set it", c.name),
                }
            }
        }
        for k in ["autobins", "autoexamples", "autotests", "autobenches"] {
            pkg.insert(k, value(false));
        }
    }
    for k in ["lints", "workspace", "profile", "dev-dependencies", "test", "bench", "example", "bin", "patch", "replace"] {
        doc.remove(k);
    }
    if let Some(t) = doc.get_mut("target").and_then(Item::as_table_mut) {
        for (_, cfg) in t.iter_mut() {
            if let Some(ct) = cfg.as_table_mut() {
                ct.remove("dev-dependencies");
            }
        }
    }
    // Dependencies: written out in full, local ones pointed into the package.
    for tp in dep_tables(&c.doc) {
        let Some(src) = table_at(&c.doc, &tp).cloned() else { continue };
        let mut new = Table::new();
        for (k, item) in src.iter() {
            let (mut t, path) = resolve_dep(c, k, item)?;
            if let Some(p) = path {
                t.insert("path", value(rel_to(&p).to_string_lossy().to_string()));
            }
            let mut inline = t.into_inline_table();
            inline.fmt();
            new.insert(k, Item::Value(toml_edit::Value::InlineTable(inline)));
        }
        let mut it: &mut Item = doc.as_item_mut();
        for p in &tp {
            it = &mut it[p.as_str()];
        }
        *it = Item::Table(new);
    }
    if is_owner {
        let rel = owner.bin_src.strip_prefix(&c.dir).with_context(|| format!("the program's source {} is outside its crate", owner.bin_src.display()))?;
        let mut bin = Table::new();
        bin.insert("name", value(owner.program.clone()));
        bin.insert("path", value(rel.to_string_lossy().to_string()));
        let mut arr = toml_edit::ArrayOfTables::new();
        arr.push(bin);
        doc.insert("bin", Item::ArrayOfTables(arr));
        // The package is its own workspace, with the lab workspace's build profiles.
        let mut ws = Table::new();
        ws.insert("resolver", value("2"));
        doc.insert("workspace", Item::Table(ws));
        let profile = fs::read_to_string(owner.workspace_root.join("Cargo.toml")).ok().and_then(|t| t.parse::<DocumentMut>().ok()).and_then(|d| d.get("profile").cloned());
        if let Some(p) = profile {
            doc.insert("profile", p);
        }
    }
    Ok(doc)
}

/// The source files of a crate the package carries: `src/` (without other programs), `build.rs`,
/// the library's own path, and every file `include_str!`/`include_bytes!` reads.
fn crate_files(c: &Crate, is_owner: bool, owner: &Owner) -> Result<Vec<PathBuf>> {
    let mut keep: BTreeSet<PathBuf> = BTreeSet::new();
    let skip_bins: Vec<PathBuf> = if is_owner { owner.other_bins.clone() } else { vec![] };
    let mut roots = vec![c.dir.join("src")];
    if let Some(lp) = c.doc.get("lib").and_then(|l| l.get("path")).and_then(Item::as_str) {
        roots.push(normalize(&c.dir.join(lp)).parent().unwrap().to_path_buf());
    }
    for r in roots {
        if !r.is_dir() {
            continue;
        }
        for rel in walk(&r)? {
            let abs = r.join(&rel);
            let in_bin = abs.strip_prefix(c.dir.join("src/bin")).is_ok();
            if in_bin && !(is_owner && same_program_dir(&abs, &owner.bin_src)) {
                continue;
            }
            if skip_bins.iter().any(|b| *b == abs) {
                continue;
            }
            keep.insert(abs.strip_prefix(&c.dir)?.to_path_buf());
        }
    }
    let build_rs = c.doc.get("package").and_then(|p| p.get("build")).and_then(Item::as_str).unwrap_or("build.rs");
    if c.dir.join(build_rs).is_file() {
        keep.insert(PathBuf::from(build_rs));
    }
    // Files the code embeds.
    let mut extra = vec![];
    for rel in &keep {
        if rel.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(c.dir.join(rel)).unwrap_or_default();
            for target in included(&text) {
                let abs = normalize(&c.dir.join(rel).parent().unwrap().join(&target));
                let Ok(r) = abs.strip_prefix(&c.dir) else {
                    bail!("{} embeds {target}, which is outside its crate", c.dir.join(rel).display());
                };
                if abs.is_dir() {
                    for f in walk(&abs)? {
                        extra.push(r.join(f));
                    }
                } else if abs.is_file() {
                    extra.push(r.to_path_buf());
                }
            }
        }
    }
    keep.extend(extra);
    Ok(keep.into_iter().collect())
}

/// Whether `file` (under src/bin/) belongs to the program whose entry point is `bin_src`.
fn same_program_dir(file: &Path, bin_src: &Path) -> bool {
    file == bin_src || (bin_src.file_name().is_some_and(|n| n == "main.rs") && file.starts_with(bin_src.parent().unwrap()))
}

/// The literal paths in `include_str!("...")` / `include_bytes!("...")`.
fn included(text: &str) -> Vec<String> {
    let mut out = vec![];
    for mac in ["include_str!(", "include_bytes!("] {
        let mut rest = text;
        while let Some(i) = rest.find(mac) {
            rest = &rest[i + mac.len()..];
            let r = rest.trim_start();
            if let Some(r) = r.strip_prefix('"') {
                if let Some(end) = r.find('"') {
                    out.push(r[..end].to_string());
                }
            }
        }
    }
    out
}

fn walk(dir: &Path) -> Result<Vec<PathBuf>> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let rel = p.strip_prefix(base)?.to_path_buf();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "target" || skipped(&rel.to_string_lossy()) {
                continue;
            }
            let ft = e.file_type()?;
            if ft.is_symlink() {
                bail!("{} is a link; packages cannot contain links", p.display());
            }
            if ft.is_dir() {
                go(base, &p, out)?;
            } else {
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = vec![];
    go(dir, dir, &mut out)?;
    out.sort();
    Ok(out)
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to.parent().unwrap())?;
    fs::copy(from, to).with_context(|| format!("cannot copy {}", from.display()))?;
    Ok(())
}

/// `a/./b/../c` → `a/c`, without touching the disk.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The path from package folder `from` to package folder `to` (both relative to the package top).
fn relative(from: &Path, to: &Path) -> PathBuf {
    let f: Vec<_> = from.components().collect();
    let t: Vec<_> = to.components().collect();
    let common = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..f.len() {
        out.push("..");
    }
    for c in &t[common..] {
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}
