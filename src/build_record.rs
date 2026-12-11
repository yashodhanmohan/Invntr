//! Build records: what produced a program's bits, not only which source (issue #3).
//!
//! Every program Invntr builds gets a record when it is built: by the kernel (`invntr build`, and
//! `invntr admit` when it builds first) or by `sh packs/install.sh` (through `invntr build-record`).
//! The record is kept in `$INVNTR_HOME/builds/<sha256 of the program>.json` (default
//! `~/.invntr/builds`), named by the program's own hash:
//!
//! - It is never inside an instrument's folder, so it changes no instrument hash: a folder's
//!   fingerprint covers every file in it, `bin/` included for the shelf's compiled instruments.
//! - It can only ever describe the exact bits it names. A program rebuilt by hand, or built by an
//!   older kernel, has no record, and its runs say "not recorded" instead of borrowing one.
//!
//! Each run record copies the fingerprint of every program the instrument runs (`"build"`), so a
//! receipt says which compiler, target, target features, flags and maths library made the bits.
//! Only what was probed is written. What cannot be seen from outside a running program (its
//! rounding mode, its handling of subnormal numbers, whether a multiply and an add were fused) is
//! listed in `not_recorded` with the reason. The shape is written down in `docs/build-records.md`.

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The record format. A reader that does not know it treats the program as not recorded.
pub const FORMAT: &str = "invntr-build-record/1";

/// The fingerprint's fields, in the order `invntr agree` reports them.
pub const FIELDS: &[&str] = &[
    "compiler", "compiler_commit", "llvm", "cargo", "target", "target_features", "rustflags", "profile", "libm", "os_maths_symbols", "sha256", "built_by",
];

/// What a build record cannot say, and why. Copied into every run record that carries a build.
pub fn not_recorded() -> Value {
    json!({
        "rounding_mode": "Set inside the running program; nothing outside it can read it. floating_point_check shows what a fresh process on this machine starts with.",
        "subnormals": "Set inside the running program, like the rounding mode. floating_point_check shows the start state.",
        "fused_multiply_add": "Not measured in the program. Rust does not fuse a multiply and an add into one rounding unless the source calls mul_add; target_features shows whether the fused instruction was there for code that asks (fma on x86-64; every aarch64 has it).",
        "nan_payloads": "Cannot reach a reading: readings are JSON, which has no NaN, and a program that writes NaN fails.",
    })
}

/// Where build records are kept: `$INVNTR_HOME/builds` (default `~/.invntr/builds`).
pub fn store() -> PathBuf {
    crate::setting("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".invntr"))
        .join("builds")
}

// ---- probes

/// `rustc -vV`, `rustc --print cfg <flags>` and `cargo -V`, as the build saw them.
pub struct Toolchain {
    pub rustc_vv: String,
    pub cfg: String,
    pub cargo_v: String,
}

/// The toolchain fields of a fingerprint, from the probes' text.
pub fn toolchain_fields(t: &Toolchain) -> Map<String, Value> {
    let line = |key: &str| t.rustc_vv.lines().find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()));
    let mut features: Vec<String> = t.cfg.lines().filter_map(|l| l.strip_prefix("target_feature=\"").and_then(|v| v.strip_suffix('"')).map(String::from)).collect();
    features.sort();
    features.dedup();
    let mut m = Map::new();
    m.insert("compiler".into(), json!(t.rustc_vv.lines().next().unwrap_or("").trim()));
    m.insert("compiler_commit".into(), json!(line("commit-hash:")));
    m.insert("llvm".into(), json!(line("LLVM version:")));
    m.insert("cargo".into(), json!(t.cargo_v.trim()));
    // No --target is ever passed, so cargo builds for the compiler's own host.
    m.insert("target".into(), json!(line("host:")));
    m.insert("target_features".into(), json!(features));
    m
}

/// One cargo build unit that made a program of this name: its hash, the artifact it wrote, and
/// the folder where cargo keeps its own record of the unit.
pub struct Unit {
    pub hash: String,
    pub artifact: PathBuf,
    pub record_dir: PathBuf,
}

/// Every release build unit in a target folder that made a binary called `program`. Cargo has
/// had two layouts, and both are read:
/// - up to cargo 1.99: the artifact is `release/deps/<crate>-<hash>` and cargo's record of the
///   unit is in `release/.fingerprint/<package>-<hash>/`;
/// - from cargo 1.100: each unit has its own folder, `release/build/<package>/<hash>/`, with the
///   artifact in `out/<crate>` and cargo's record in `fingerprint/`.
/// The layout is cargo's, not ours: where neither is found, the list is empty.
pub fn cargo_units(target_dir: &Path, program: &str) -> Vec<Unit> {
    let release = target_dir.join("release");
    let krate = program.replace('-', "_");
    let record = format!("bin-{program}.json");
    let is_hash = |h: &str| h.len() == 16 && h.chars().all(|c| c.is_ascii_hexdigit());
    let mut units = vec![];
    let prefix = format!("{krate}-");
    let records: Vec<PathBuf> = fs::read_dir(release.join(".fingerprint")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    for e in fs::read_dir(release.join("deps")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(h) = name.strip_prefix(&prefix) else { continue };
        if !is_hash(h) {
            continue;
        }
        let suffix = format!("-{h}");
        let record_dir = records
            .iter()
            .find(|d| d.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&suffix)) && d.join(&record).is_file())
            .cloned()
            .unwrap_or_else(|| release.join(".fingerprint").join(format!("{program}{suffix}")));
        units.push(Unit { hash: h.to_string(), artifact: e.path(), record_dir });
    }
    for package in fs::read_dir(release.join("build")).into_iter().flatten().flatten() {
        for unit in fs::read_dir(package.path()).into_iter().flatten().flatten() {
            let h = unit.file_name().to_string_lossy().to_string();
            let artifact = unit.path().join("out").join(&krate);
            if is_hash(&h) && artifact.is_file() {
                units.push(Unit { hash: h, artifact, record_dir: unit.path().join("fingerprint") });
            }
        }
    }
    units.sort_by(|a, b| a.artifact.cmp(&b.artifact));
    units
}

/// The cargo build unit that made exactly these bits: the artifact with this SHA-256 among
/// `cargo_units`, and the flags cargo itself recorded for that unit (`bin-<program>.json` in the
/// unit's record folder). `None` when no artifact in the target folder has these bits. The flags
/// are `None` when cargo's own record of them cannot be read.
pub fn cargo_unit(target_dir: &Path, program: &str, sha256: &str) -> Option<(String, Option<Vec<String>>)> {
    let unit = cargo_units(target_dir, program).into_iter().find(|u| crate::lab::sha256_file(&u.artifact).ok().as_deref() == Some(sha256))?;
    let flags = fs::read(unit.record_dir.join(format!("bin-{program}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["rustflags"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()));
    Some((unit.hash, flags))
}

/// Every `libm` version a `Cargo.lock` pins, sorted.
pub fn libm_versions(lock: &str) -> Vec<String> {
    let mut out: Vec<String> = lock
        .split("[[package]]")
        .skip(1)
        .filter(|b| field(b, "name") == Some("libm"))
        .filter_map(|b| field(b, "version").map(String::from))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"'))
    })
}

/// The `[profile.release]` table exactly as the manifest declares it (`{}` when it declares none).
/// Settings it does not declare take the defaults of the cargo version recorded beside it.
pub fn declared_release_profile(cargo_toml: &str) -> Value {
    let Ok(doc) = cargo_toml.parse::<toml_edit::DocumentMut>() else { return json!({}) };
    doc.get("profile").and_then(|p| p.get("release")).map(item_json).unwrap_or_else(|| json!({}))
}

fn item_json(item: &toml_edit::Item) -> Value {
    use toml_edit::Item;
    match item {
        Item::Value(v) => value_json(v),
        Item::Table(t) => Value::Object(t.iter().map(|(k, v)| (k.to_string(), item_json(v))).collect()),
        Item::ArrayOfTables(a) => Value::Array(a.iter().map(|t| Value::Object(t.iter().map(|(k, v)| (k.to_string(), item_json(v))).collect())).collect()),
        Item::None => Value::Null,
    }
}

fn value_json(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as V;
    match v {
        V::String(s) => json!(s.value()),
        V::Integer(i) => json!(i.value()),
        V::Float(f) => json!(f.value()),
        V::Boolean(b) => json!(b.value()),
        V::Datetime(d) => json!(d.value().to_string()),
        V::Array(a) => Value::Array(a.iter().map(value_json).collect()),
        V::InlineTable(t) => Value::Object(t.iter().map(|(k, v)| (k.to_string(), value_json(v))).collect()),
    }
}

/// The flags as one line, with this machine's folders replaced by labels: a record must not carry
/// a person's paths, and two machines that pass the same flags must record the same text.
pub fn tidy_flags(flags: &[String], labels: &[(PathBuf, &str)]) -> String {
    let mut s = flags.join(" ");
    for (p, label) in labels {
        let p = p.to_string_lossy();
        if !p.is_empty() {
            s = s.replace(p.as_ref(), label);
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(|h| h.to_string_lossy().to_string()).filter(|h| h.len() > 1) {
        s = s.replace(&home, "~");
    }
    s
}

// ---- the floating-point environment a fresh process starts with

/// Known-answer sums, measured once per kernel process, in the kernel's own process: the rounding
/// direction and whether subnormal numbers survive. A program started on this machine starts in
/// the same state unless it changes it itself; the instrument's own process is not probed.
pub fn floating_point_check() -> Value {
    static ONCE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        use std::hint::black_box;
        // 1 + 0.75 ulp(1), and its negative: each rounding direction gives a different pair.
        let one = black_box(1.0f64);
        let bit = black_box(1.5 * f64::EPSILON / 2.0);
        let up = black_box(one + bit);
        let down = black_box(-one - bit);
        // The smallest normal number halved (a subnormal result), and the smallest subnormal doubled (a subnormal input).
        let result = black_box(f64::MIN_POSITIVE) * black_box(0.5);
        let input = black_box(f64::from_bits(1)) * black_box(2.0);
        json!({
            "rounding": classify_rounding(up, down),
            "subnormal_results": if result == 0.0 { "flushed to zero" } else { "kept" },
            "subnormal_inputs": if input == 0.0 { "read as zero" } else { "kept" },
            "measured": "by known-answer sums in the kernel's own process before the run; the instrument's process is not probed",
        })
    })
    .clone()
}

/// Which rounding direction gives these two sums: `1 + 0.75 ulp` and `-1 - 0.75 ulp`.
pub fn classify_rounding(up: f64, down: f64) -> &'static str {
    let next = 1.0 + f64::EPSILON;
    match (up == next, down == -next, up == 1.0, down == -1.0) {
        (true, true, _, _) => "to nearest",
        (_, _, true, true) => "toward zero",
        (_, true, true, _) => "downward",
        (true, _, _, true) => "upward",
        _ => "not recognised",
    }
}

// ---- writing a record

/// What a record needs to know about one build.
pub struct Build<'a> {
    /// The program as installed (`instruments/<name>/bin/<program>`).
    pub program: &'a Path,
    /// The cargo target folder that made it.
    pub target_dir: &'a Path,
    /// The folder holding the `Cargo.toml` and `Cargo.lock` the build used.
    pub manifest_dir: &'a Path,
    /// Who built it: "invntr build" or "packs/install.sh core".
    pub built_by: &'a str,
    /// Folders to hide in the flags, with their labels.
    pub labels: &'a [(PathBuf, &'a str)],
}

/// Probe, write `<store>/<sha256>.json`, and return the record. `tool` runs `rustc` or `cargo`
/// with arguments, the same way the build ran them, and returns standard output.
pub fn write(b: &Build, tool: &dyn Fn(&str, &[String]) -> Result<String>) -> Result<Value> {
    let program = b.program.file_name().context("a program path")?.to_string_lossy().to_string();
    let sha = crate::lab::sha256_file(b.program)?;
    let Some((unit, flags)) = cargo_unit(b.target_dir, &program, &sha) else {
        bail!("{program}: no program with these bits in {}; it was not built there", b.target_dir.display());
    };
    let rustc_vv = tool("rustc", &["-vV".into()])?;
    // The compiler probed now must be the one cargo used in this target folder: cargo keeps the
    // `rustc -vV` it ran in `.rustc_info.json`. After a toolchain change between the build and
    // the record, nothing is written rather than a wrong compiler.
    let used = fs::read_to_string(b.target_dir.join(".rustc_info.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    match used {
        Some(info) if info["outputs"].as_object().is_some_and(|o| o.values().any(|v| v["stdout"].as_str() == Some(rustc_vv.as_str()))) => {}
        Some(_) => bail!("{program}: the compiler on the path now ({}) is not the one cargo last used in {}; build again, then record", rustc_vv.lines().next().unwrap_or(""), b.target_dir.display()),
        None => bail!("{program}: cargo's record of the compiler it used ({}/.rustc_info.json) is missing or unreadable", b.target_dir.display()),
    }
    let cargo_v = tool("cargo", &["-V".into()])?;
    let mut fp = Map::new();
    fp.insert("program".into(), json!(program));
    fp.insert("sha256".into(), json!(sha));
    let mut missing = Map::new();
    match &flags {
        Some(f) => {
            let mut args = vec!["--print".to_string(), "cfg".to_string()];
            args.extend(f.iter().cloned());
            let cfg = tool("rustc", &args)?;
            fp.extend(toolchain_fields(&Toolchain { rustc_vv, cfg, cargo_v }));
            fp.insert("rustflags".into(), json!(tidy_flags(f, b.labels)));
        }
        None => {
            fp.extend(toolchain_fields(&Toolchain { rustc_vv, cfg: String::new(), cargo_v }));
            fp.insert("rustflags".into(), Value::Null);
            fp.insert("target_features".into(), Value::Null);
            missing.insert("rustflags".into(), json!("cargo's own record of the flags for this build could not be read"));
            missing.insert("target_features".into(), json!("they depend on the flags, which were not read"));
        }
    }
    let toml = fs::read_to_string(b.manifest_dir.join("Cargo.toml")).unwrap_or_default();
    fp.insert("profile".into(), json!({"name": "release", "declared": declared_release_profile(&toml)}));
    let lock = fs::read_to_string(b.manifest_dir.join("Cargo.lock")).with_context(|| format!("no Cargo.lock in {}", b.manifest_dir.display()))?;
    fp.insert("libm".into(), json!(libm_versions(&lock)));
    match crate::build::os_math_symbols(b.program) {
        Some(found) => {
            fp.insert("os_maths_symbols".into(), json!(found));
        }
        None => {
            fp.insert("os_maths_symbols".into(), Value::Null);
            missing.insert("os_maths_symbols".into(), json!("nm is not installed, so the program's imports were not read"));
        }
    }
    fp.insert("built_by".into(), json!(b.built_by));
    if !missing.is_empty() {
        fp.insert("missing".into(), Value::Object(missing));
    }
    let rec = json!({
        "format": FORMAT, "time": crate::lab::now(), "cargo_unit": unit,
        "fingerprint": Value::Object(fp), "not_recorded": not_recorded(),
    });
    let dir = store();
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".{sha}.{}.partial", std::process::id()));
    fs::write(&tmp, serde_json::to_string_pretty(&rec)?)?;
    fs::rename(&tmp, dir.join(format!("{sha}.json")))?;
    Ok(rec)
}

/// The fingerprint recorded for exactly these bits, if any.
pub fn lookup(sha256: &str) -> std::result::Result<Value, String> {
    let path = store().join(format!("{sha256}.json"));
    let text = fs::read_to_string(&path).map_err(|_| "no build record for these bits: the program was built before build records existed, by an older kernel, or outside invntr build and packs/install.sh. To get one, build it again: invntr build <name> for a package built from source, sh packs/install.sh for the shelf's programs".to_string())?;
    let rec: Value = serde_json::from_str(&text).map_err(|_| "its build record is not valid JSON".to_string())?;
    if rec["format"] != FORMAT {
        return Err(format!("its build record has format {}, which this kernel does not read", rec["format"]));
    }
    if rec["fingerprint"]["sha256"] != sha256 {
        return Err("its build record names other bits".into());
    }
    Ok(rec["fingerprint"].clone())
}

/// What goes in a run record's `"build"`: the fingerprint of every program the instrument runs
/// (or why there is none), what no build record can say, and the floating-point start state.
pub fn for_run(inst: &crate::instrument::Instrument) -> Value {
    let programs: Vec<Value> = inst
        .built_programs()
        .iter()
        .map(|p| {
            let path = inst.dir.join("bin").join(p);
            match crate::lab::sha256_file(&path) {
                Err(_) => json!({"program": p, "recorded": false, "why": "the program is not there"}),
                Ok(sha) => match lookup(&sha) {
                    Ok(fp) => fp,
                    Err(why) => json!({"program": p, "sha256": sha, "recorded": false, "why": why}),
                },
            }
        })
        .collect();
    json!({"programs": programs, "not_recorded": not_recorded(), "floating_point_check": floating_point_check()})
}

// ---- comparing two runs' builds (`invntr agree`)

/// How two runs' builds differ, field by field. `None` when both were recorded and are the same.
/// A run without `"build"` (made before build records, by kernel 0.2.3 or earlier) or a program
/// without a record is reported as not recorded, never as a difference.
pub fn compare(here: &Value, there: &Value) -> Option<Value> {
    let side = |b: &Value| -> Option<Vec<Value>> { b["programs"].as_array().cloned() };
    let (h, t) = match (side(here), side(there)) {
        (None, None) => return Some(json!({"not_recorded": "here and there"})),
        (None, Some(_)) => return Some(json!({"not_recorded": "here"})),
        (Some(_), None) => return Some(json!({"not_recorded": "there"})),
        (Some(h), Some(t)) => (h, t),
    };
    let mut fields = Map::new();
    let mut unrecorded = vec![];
    let names: Vec<String> = h.iter().chain(t.iter()).filter_map(|p| p["program"].as_str().map(String::from)).fold(vec![], |mut v, n| {
        if !v.contains(&n) {
            v.push(n);
        }
        v
    });
    let many = names.len() > 1;
    for name in &names {
        let find = |list: &[Value]| list.iter().find(|p| p["program"] == name.as_str()).cloned();
        let (a, b) = (find(&h), find(&t));
        let rec = |p: &Option<Value>| p.as_ref().is_some_and(|p| p["recorded"] != false);
        match (rec(&a), rec(&b)) {
            (true, true) => {}
            (false, false) => {
                unrecorded.push(format!("{name}: here and there"));
                continue;
            }
            (false, true) => {
                unrecorded.push(format!("{name}: here"));
                continue;
            }
            (true, false) => {
                unrecorded.push(format!("{name}: there"));
                continue;
            }
        }
        let (a, b) = (a.unwrap(), b.unwrap());
        for f in FIELDS {
            if a[*f] == b[*f] {
                continue;
            }
            let key = if many { format!("{name}.{f}") } else { f.to_string() };
            let d = if *f == "target_features" && a[*f].is_array() && b[*f].is_array() {
                let set = |v: &Value| v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<std::collections::BTreeSet<String>>();
                let (x, y) = (set(&a[*f]), set(&b[*f]));
                json!({"only_here": x.difference(&y).collect::<Vec<_>>(), "only_there": y.difference(&x).collect::<Vec<_>>()})
            } else {
                json!({"here": a[*f], "there": b[*f]})
            };
            fields.insert(key, d);
        }
    }
    let (fa, fb) = (&here["floating_point_check"], &there["floating_point_check"]);
    if fa.is_object() && fb.is_object() {
        for k in ["rounding", "subnormal_results", "subnormal_inputs"] {
            if fa[k] != fb[k] {
                fields.insert(format!("floating_point_check.{k}"), json!({"here": fa[k], "there": fb[k]}));
            }
        }
    }
    if fields.is_empty() && unrecorded.is_empty() {
        return None;
    }
    let mut out = json!({});
    if !fields.is_empty() {
        out["differ"] = Value::Object(fields);
    }
    if !unrecorded.is_empty() {
        out["not_recorded"] = json!(unrecorded.join("; "));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(compiler: &str, features: &[&str]) -> Value {
        json!({"programs": [{"program": "bench-x", "sha256": compiler, "compiler": compiler, "target": "aarch64-apple-darwin", "target_features": features,
               "rustflags": "-C llvm-args=-disable-fp-call-folding", "libm": ["0.2.15"]}],
               "floating_point_check": {"rounding": "to nearest", "subnormal_results": "kept", "subnormal_inputs": "kept"}})
    }

    #[test]
    fn toolchain_fields_come_from_the_probes() {
        let t = Toolchain {
            rustc_vv: "rustc 1.98.1 (48a229cea 2026-09-01)\nbinary: rustc\ncommit-hash: 48a229ce\ncommit-date: 2026-09-01\nhost: aarch64-apple-darwin\nrelease: 1.98.1\nLLVM version: 22.1.8\n".into(),
            cfg: "debug_assertions\ntarget_arch=\"aarch64\"\ntarget_feature=\"neon\"\ntarget_feature=\"aes\"\ntarget_os=\"macos\"\n".into(),
            cargo_v: "cargo 1.98.1 (797e8a9bc 2026-08-05)\n".into(),
        };
        let m = toolchain_fields(&t);
        assert_eq!(m["compiler"], "rustc 1.98.1 (48a229cea 2026-09-01)");
        assert_eq!(m["compiler_commit"], "48a229ce");
        assert_eq!(m["llvm"], "22.1.8");
        assert_eq!(m["target"], "aarch64-apple-darwin");
        assert_eq!(m["target_features"], json!(["aes", "neon"]));
        assert_eq!(m["cargo"], "cargo 1.98.1 (797e8a9bc 2026-08-05)");
    }

    #[test]
    fn both_cargo_layouts_are_read() {
        // Each layout laid out by hand, as cargo 1.99 and cargo 1.100 were seen to write them.
        let base = std::env::temp_dir().join(format!("invntr-layout-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let flags = r#"{"rustc":1,"rustflags":["-C","llvm-args=-disable-fp-call-folding"]}"#;
        let old = base.join("old");
        fs::create_dir_all(old.join("release/deps")).unwrap();
        fs::create_dir_all(old.join("release/.fingerprint/my-pack-00112233aabbccdd")).unwrap();
        fs::write(old.join("release/deps/my_prog-00112233aabbccdd"), b"old bits").unwrap();
        fs::write(old.join("release/deps/my_prog-00112233aabbccdd.d"), b"dep info, not a program").unwrap();
        fs::write(old.join("release/.fingerprint/my-pack-00112233aabbccdd/bin-my-prog.json"), flags).unwrap();
        let new = base.join("new");
        fs::create_dir_all(new.join("release/build/my-pack/ffeeddccbbaa0099/out")).unwrap();
        fs::create_dir_all(new.join("release/build/my-pack/ffeeddccbbaa0099/fingerprint")).unwrap();
        fs::write(new.join("release/build/my-pack/ffeeddccbbaa0099/out/my_prog"), b"new bits").unwrap();
        fs::write(new.join("release/build/my-pack/ffeeddccbbaa0099/fingerprint/bin-my-prog.json"), flags).unwrap();
        let want = Some(vec!["-C".to_string(), "llvm-args=-disable-fp-call-folding".to_string()]);
        let sha = |p: PathBuf| crate::lab::sha256_file(&p).unwrap();
        let old_sha = sha(old.join("release/deps/my_prog-00112233aabbccdd"));
        let new_sha = sha(new.join("release/build/my-pack/ffeeddccbbaa0099/out/my_prog"));
        assert_eq!(cargo_unit(&old, "my-prog", &old_sha), Some(("00112233aabbccdd".to_string(), want.clone())));
        assert_eq!(cargo_unit(&new, "my-prog", &new_sha), Some(("ffeeddccbbaa0099".to_string(), want)));
        // Bits that no unit made are not attributed to one, in either layout.
        assert_eq!(cargo_unit(&old, "my-prog", &new_sha), None);
        assert_eq!(cargo_unit(&new, "my-prog", &old_sha), None);
        assert_eq!((cargo_units(&old, "my-prog").len(), cargo_units(&new, "my-prog").len(), cargo_units(&new, "other").len()), (1, 1, 0));
        // The unit is found without cargo's record; only the flags are then unknown.
        fs::remove_file(new.join("release/build/my-pack/ffeeddccbbaa0099/fingerprint/bin-my-prog.json")).unwrap();
        assert_eq!(cargo_unit(&new, "my-prog", &new_sha), Some(("ffeeddccbbaa0099".to_string(), None)));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn libm_versions_are_read_from_the_lock() {
        let lock = "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"libm\"\nversion = \"0.2.15\"\nsource = \"x\"\n\n[[package]]\nname = \"libm\"\nversion = \"0.2.8\"\n";
        assert_eq!(libm_versions(lock), vec!["0.2.15", "0.2.8"]);
        assert!(libm_versions("version = 4\n[[package]]\nname = \"a\"\n").is_empty());
    }

    #[test]
    fn the_declared_profile_is_kept_as_written() {
        assert_eq!(declared_release_profile("[package]\nname='a'\n[profile.release]\nlto = \"thin\"\ncodegen-units = 1\n"), json!({"lto": "thin", "codegen-units": 1}));
        assert_eq!(declared_release_profile("[package]\nname='a'\n"), json!({}));
    }

    #[test]
    fn flags_lose_machine_folders() {
        let flags: Vec<String> = ["--remap-path-prefix=/Users/x/.invntr/build-cache/k/work/src=/invntr/package", "-C", "llvm-args=-disable-fp-call-folding"].iter().map(|s| s.to_string()).collect();
        let s = tidy_flags(&flags, &[(PathBuf::from("/Users/x/.invntr/build-cache/k/work"), "<build folder>")]);
        assert_eq!(s, "--remap-path-prefix=<build folder>/src=/invntr/package -C llvm-args=-disable-fp-call-folding");
    }

    #[test]
    fn rounding_directions_are_told_apart() {
        let n = 1.0 + f64::EPSILON;
        assert_eq!(classify_rounding(n, -n), "to nearest");
        assert_eq!(classify_rounding(1.0, -1.0), "toward zero");
        assert_eq!(classify_rounding(1.0, -n), "downward");
        assert_eq!(classify_rounding(n, -1.0), "upward");
        assert_eq!(classify_rounding(2.0, 0.0), "not recognised");
        // This machine, measured: Rust programs start rounding to nearest with subnormals kept.
        let c = floating_point_check();
        assert_eq!(c["rounding"], "to nearest");
        assert_eq!(c["subnormal_results"], "kept");
        assert_eq!(c["subnormal_inputs"], "kept");
    }

    #[test]
    fn same_builds_have_no_difference() {
        assert_eq!(compare(&fp("rustc 1.98.1", &["neon"]), &fp("rustc 1.98.1", &["neon"])), None);
    }

    #[test]
    fn a_different_toolchain_is_named_field_by_field() {
        let d = compare(&fp("rustc 1.98.1", &["neon", "aes"]), &fp("rustc 1.99.1", &["neon", "fma"])).unwrap();
        assert_eq!(d["differ"]["compiler"], json!({"here": "rustc 1.98.1", "there": "rustc 1.99.1"}));
        assert_eq!(d["differ"]["target_features"], json!({"only_here": ["aes"], "only_there": ["fma"]}));
        assert!(d["differ"].get("libm").is_none() && d["differ"].get("rustflags").is_none());
    }

    #[test]
    fn a_run_from_before_build_records_is_not_recorded_not_different() {
        let old = json!(null);
        assert_eq!(compare(&old, &fp("rustc 1.98.1", &[])).unwrap(), json!({"not_recorded": "here"}));
        assert_eq!(compare(&fp("rustc 1.98.1", &[]), &old).unwrap(), json!({"not_recorded": "there"}));
        let unrec = json!({"programs": [{"program": "bench-x", "sha256": "ab", "recorded": false, "why": "no build record"}]});
        let d = compare(&unrec, &fp("rustc 1.98.1", &[])).unwrap();
        assert_eq!(d, json!({"not_recorded": "bench-x: here"}));
    }
}
