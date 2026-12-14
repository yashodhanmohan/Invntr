//! Running instruments: the gate, reference resolution, the subprocess protocol, the journal
//! record, selftests (admission) and replays.
//!
//! The protocol an instrument implements:
//!   - It is started with its working folder as the current directory, holding `request.json`:
//!     {"verb": "run", "inputs": {...}}. File inputs are staged under `inputs/`.
//!   - It writes `result.json`: {"values": {...}} on success, or {"error": "...", "hint": "..."}.
//!   - Any file it writes under `out/` becomes an output of the run.
//!   - Its stdout and stderr are kept in the store as the run's log; they never reach MCP.

use crate::instrument::{self, Instrument};
use crate::lab::{now, sha256_hex, Admission, Lab};
use crate::sandbox;
use crate::units;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::process::Stdio;
use std::time::{Duration, Instant};

pub struct Plan<'a> {
    pub kind: &'a str,
    pub gate: bool,
    pub parent: Option<String>,
    /// For replays: the exact input files the original run used (input name -> hash).
    pub pinned_files: Option<Map<String, Value>>,
    /// For sweep members: the sweep's run id, kept in the member's record as `"sweep"`.
    pub sweep: Option<String>,
    /// For sweep members: what the whole sweep will do (`"sweep_plan"`: members, collect, varied,
    /// within, study), so a window following the journal can say "37 of 120" while it runs.
    pub sweep_plan: Option<Value>,
    /// For calibration trials: the calibration's run id, kept in the trial's record as
    /// `"calibration"`, and what the trial is for (`"calibration_plan"`: trial, role, parameters,
    /// comparisons, budget, study).
    pub calibration: Option<String>,
    pub calibration_plan: Option<Value>,
    /// For sweep members and calibration trials: the files the sweep or calibration started on.
    /// A member whose files are other ones now is refused, even when those are admitted too.
    pub pin: Option<&'a Pin>,
    /// For the known answers of a staged next version (`invntr upgrade stage`, issue #11 step 8):
    /// the mirror's id, kept in the record as `"upgrade"`. The run is gated off and its kind is
    /// `staged_selftest`; the register is never touched by it.
    pub upgrade: Option<String>,
}

impl Default for Plan<'_> {
    fn default() -> Self {
        Plan { kind: "run", gate: true, parent: None, pinned_files: None, sweep: None, sweep_plan: None, calibration: None, calibration_plan: None, pin: None, upgrade: None }
    }
}

/// `"refusal"` of a sweep member or calibration trial refused because its instrument's files are
/// not the ones the sweep or calibration started on (issue #11, rule 10: one version).
pub const OTHER_VERSION: &str = "other_version";

/// What a sweep or a calibration started on (issue #11, rule 10): the fingerprint and version it
/// was let through the gate on, the same as its own record's `swept_instrument_hash` or
/// `calibrated_instrument_hash`. Every member runs those files, or is refused.
pub struct Pin {
    /// `"sweep"` or `"calibration"`: the word the refusal uses.
    pub of: &'static str,
    pub hash: String,
    pub version: String,
}

impl Pin {
    /// What the sweep or calibration started on and what its files are now, in words:
    /// `this sweep started on scale 1.0.0 (38544dbfe68f); its files are now 1.0.1 (e75c4fe110d7)`.
    pub fn moved(&self, name: &str, version: &str, hash: &str) -> String {
        format!("this {} started on {name} {} ({}); its files are now {version} ({})", self.of, self.version, short(&self.hash), short(hash))
    }

    /// The error of a member or trial refused because the files moved.
    fn refusal(&self, name: &str, version: &str, hash: &str) -> String {
        let rest = if self.of == "calibration" { "its finished trials are kept; run the calibration again to fit the new files" } else { "its finished members are kept; run the sweep again for the rest" };
        format!("{}. A {} runs one version: {rest}", self.moved(name, version, hash), self.of)
    }

    /// What to do next: run the sweep or calibration again (never a selftest: the files may be
    /// admitted, they are only not the ones this one started on).
    pub fn hint(&self) -> String {
        format!("run the {} again once the instrument's files stop changing: it starts on the files as they are then, if they are admitted", self.of)
    }
}

/// Runs an instrument once and journals the result, whatever happens. Returns the record.
pub fn execute(lab: &Lab, inst: &Instrument, raw: &Value, plan: Plan) -> Result<Value> {
    // The session's allowlist, before anything is journalled: a refusal here leaves no record.
    lab.may(&inst.name, if plan.kind == "selftest" { "be admitted" } else { "run" })?;
    let id = lab.next_id()?;
    // The fingerprint and the version from the same read of the files: a sweep's members share
    // an instrument loaded once, and its files may have been replaced since. Compiled Python where
    // Python would load it (issue #42) refuses the run, with a record, as the gate below does;
    // the record keeps the fingerprint of the files, which never includes such files.
    let (fp, unclosed) = match inst.fingerprint() {
        Ok(fp) => (Some(fp), None),
        Err(e) => match instrument::unclosed_code(&e) {
            // The files' fingerprint for the record; none when it cannot be taken (a link to
            // nothing), and the refusal is recorded all the same.
            Some(code) => (inst.fingerprint_of_files().ok(), Some((code, format!("{e:#}")))),
            None => return Err(e),
        },
    };
    let version = fp.as_ref().map(|f| f.version.clone()).unwrap_or_else(|| inst.version());
    // `source_hash` comes from the same read as `instrument_hash` (never a second look at the
    // files), so the two always describe the same files: equal for a script, the source alone
    // (what `invntr admit` reports) for a package built from source. Null when the hash is.
    let (inst_hash, source_hash) = fp.map(|f| (f.hash, json!(f.source_hash))).unwrap_or((String::new(), Value::Null));
    let mut rec = json!({
        "id": id, "kind": plan.kind, "time": now(), "instrument": inst.name,
        "version": version, "instrument_hash": if inst_hash.is_empty() { Value::Null } else { json!(inst_hash) }, "source_hash": source_hash, "inputs": raw,
    });
    if let Some(p) = &plan.parent {
        rec["parent"] = json!(p);
    }
    if let Some(s) = &plan.sweep {
        rec["sweep"] = json!(s);
    }
    if let Some(sp) = &plan.sweep_plan {
        rec["sweep_plan"] = sp.clone();
    }
    if let Some(c) = &plan.calibration {
        rec["calibration"] = json!(c);
    }
    if let Some(cp) = &plan.calibration_plan {
        rec["calibration_plan"] = cp.clone();
    }
    if let Some(u) = &plan.upgrade {
        rec["upgrade"] = json!(u);
    }
    // The references as written (`@r0012:key`, `@r0012/file`), before they are resolved: the
    // journal keeps resolved inputs, and this is what `invntr stale` follows.
    // Always written, [] when there are none: a record without "refs" predates this and its
    // value references are not known.
    rec["refs"] = json!(references(raw));

    if let Some((code, why)) = unclosed {
        rec["refusal"] = json!(code);
        return finish(lab, rec, "refused", Some(why), Some(UNCLOSED_HINT.into()));
    }

    // One version per sweep or calibration (issue #11, rule 10), before the gate: files that
    // are not the ones it started on are refused even when they are admitted.
    if let Some(pin) = plan.pin.filter(|p| p.hash != inst_hash) {
        rec["refusal"] = json!(OTHER_VERSION);
        return finish(lab, rec, "refused", Some(pin.refusal(&inst.name, &version, &inst_hash)), Some(pin.hint()));
    }

    if plan.gate {
        let why = match lab.register()?.judge(&inst.name, Ok(&inst_hash)) {
            Admission::Admitted => None,
            Admission::NotAdmitted => Some(format!("{} has not passed its selftest", inst.name)),
            // (Unhashable cannot happen here: the hash was taken above.)
            Admission::Changed { .. } | Admission::Unhashable(_) => Some(format!("{} changed since it passed its selftest", inst.name)),
        };
        if let Some(why) = why {
            return finish(lab, rec, "refused", Some(why), Some(format!("run invntr_selftest with instrument \"{}\"", inst.name)));
        }
    }

    // References resolved, and the unit of every number that passes checked before the run
    // starts (units.rs): what was checked, converted or could not be checked goes in "units".
    // Written whenever resolution ran ([] without references); a record without it predates the
    // unit check or was refused at the gate.
    let (resolved, units, mismatches) = match check_refs(lab, inst, raw) {
        Ok(v) => v,
        Err(e) => return finish(lab, rec, "invalid", Some(format!("{e:#}")), None),
    };
    rec["units"] = json!(units);
    if !mismatches.is_empty() {
        rec["errors"] = json!(mismatches);
        return finish(lab, rec, "invalid", Some(mismatches.join("; ")), Some(UNITS_HINT.into()));
    }
    let inputs = match inst.validate(&resolved) {
        Ok(v) => v,
        Err(errs) => {
            rec["errors"] = json!(errs);
            return finish(lab, rec, "invalid", Some(errs.join("; ")), Some("fix the inputs listed in errors; invntr_instruments shows the schema".into()));
        }
    };
    rec["inputs"] = inputs.clone();

    let scratch = lab.scratch(&id);
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(scratch.join("out"))?;
    fs::create_dir_all(scratch.join("inputs"))?;

    // Stage file inputs from the store.
    let mut staged = inputs.clone();
    let mut input_files = Map::new();
    // Where each staged file came from, as the kernel resolved it: an instrument inside the
    // sandbox cannot read the journal, so the kernel tells it (`request.json` "provenance").
    let mut provenance = Map::new();
    // Every staged name, across all file inputs: two inputs that bring files with the same name
    // (two runs' `extracted.csv`) must not overwrite each other.
    let mut taken: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for key in inst.file_inputs() {
        // A file input is one reference, or a list of them.
        let (refs, many): (Vec<String>, bool) = match inputs.get(&key) {
            Some(Value::String(r)) => (vec![r.clone()], false),
            Some(Value::Array(a)) => (a.iter().filter_map(|v| v.as_str().map(String::from)).collect(), true),
            _ => continue,
        };
        let pinned: Vec<Option<String>> = match plan.pinned_files.as_ref().and_then(|p| p.get(&key)) {
            Some(Value::String(h)) => vec![Some(h.clone())],
            Some(Value::Array(a)) => a.iter().map(|h| h.as_str().map(String::from)).collect(),
            _ => vec![],
        };
        let mut locals = vec![];
        let mut hashes = vec![];
        let mut sources = vec![];
        for (n, r) in refs.iter().enumerate() {
            let hash = match pinned.get(n).cloned().flatten() {
                Some(h) => h,
                None => match file_ref(lab, r) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = fs::remove_dir_all(&scratch);
                        return finish(lab, rec, "invalid", Some(format!("input '{key}': {e:#}")), Some("file inputs look like \"@r0003/deflection.csv\"; invntr_show lists a run's files".into()));
                    }
                },
            };
            // Keep the producing run's file name: instruments detect formats by extension.
            let fname = r.rsplit('/').next().filter(|n| !n.is_empty() && !n.contains("..")).unwrap_or(&key).to_string();
            // The file keeps its name (instruments detect formats by extension). A name already taken
            // by another file goes in a folder of its own: inputs/<input>/<n>/<name>.
            let mut local = format!("inputs/{fname}");
            if taken.contains(&local) {
                local = format!("inputs/{key}/{n}/{fname}");
                fs::create_dir_all(scratch.join(format!("inputs/{key}/{n}")))?;
            }
            taken.insert(local.clone());
            fs::copy(lab.object(&hash), scratch.join(&local))?;
            let src = ref_run(r).and_then(|run| lab.find_run(&run).ok().map(|rec| (run, rec)));
            sources.push(match src {
                Some((run, rec)) => json!({"file": local, "sha256": hash, "run": run, "instrument": rec["instrument"], "version": rec["version"], "time": rec["time"]}),
                None => json!({"file": local, "sha256": hash}),
            });
            locals.push(local);
            hashes.push(hash);
        }
        if many {
            staged[&key] = json!(locals);
            input_files.insert(key.clone(), json!(hashes));
            provenance.insert(key, json!(sources));
        } else {
            staged[&key] = json!(locals[0]);
            input_files.insert(key.clone(), json!(hashes[0]));
            provenance.insert(key, sources.swap_remove(0));
        }
    }
    rec["input_files"] = Value::Object(input_files);
    // What made the program's bits (issue #3): its build record, looked up by the program's own
    // hash, or why there is none. Not part of any hash: the instrument hash, the run id and the
    // readings are what they were before build records.
    rec["build"] = crate::build_record::for_run(inst);
    fs::write(scratch.join("request.json"), serde_json::to_string_pretty(&json!({"verb": "run", "inputs": staged, "provenance": provenance}))?)?;

    let started = Instant::now();
    let cmd = inst.command();
    let stdout = fs::File::create(scratch.join("stdout.log"))?;
    let stderr = fs::File::create(scratch.join("stderr.log"))?;
    let mut prepared = match sandbox::prepare(&cmd, &lab.root, &lab.instruments, &inst.dir, &scratch) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_dir_all(&scratch);
            return finish(lab, rec, "failed", Some(format!("could not prepare sandbox for {:?}: {e:#}", cmd[0])), Some("check the instrument's \"command\" and uv environment".into()));
        }
    };
    rec["sandbox"] = json!(prepared.mode);
    let spawned = prepared
        .command
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_dir_all(&scratch);
            return finish(lab, rec, "failed", Some(format!("could not start {:?}: {e}", cmd[0])), Some("check the instrument's \"command\"".into()));
        }
    };
    let limit = Duration::from_secs_f64(inst.timeout_s());
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if started.elapsed() > limit {
            #[cfg(unix)]
            // The whole process group (the sandbox puts the run in its own), by the system call:
            // Linux's /usr/bin/kill silently ignores `kill -KILL -<group>`.
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    rec["duration_s"] = json!((started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0);

    let mut log = fs::read(scratch.join("stdout.log")).unwrap_or_default();
    let err_bytes = fs::read(scratch.join("stderr.log")).unwrap_or_default();
    if !err_bytes.is_empty() {
        log.extend_from_slice(b"\n--- stderr ---\n");
        log.extend_from_slice(&err_bytes);
    }
    rec["log"] = json!(lab.put(&log)?);

    // The files again, now the program has ended, by the same function as at the gate (issue
    // #38). If they are not the files the gate let through, the readings may have come from
    // other files, perhaps files never admitted: the run fails, before result.json or out/ is
    // read, so no reading and no output file reaches the record or the store. The log is kept.
    // This check wins over every other ending (a timeout, a crash, the instrument's own
    // refusal), so a refusal case can never pass on other files.
    // What it does not see: files swapped and swapped back while the program ran (the end looks
    // like the start). An edit in place is seen even when it keeps the file's size and sets its
    // modification time back: the hash cache in lab.rs also keys on the change time, which a
    // program cannot set. docs/run-records.md says so.
    if let Some((after, error)) = moved_since(inst, &inst_hash) {
        let _ = fs::remove_dir_all(&scratch);
        rec["error_source"] = json!(FILES_CHANGED);
        rec["instrument_hash_after"] = json!(after.as_ref().map(|f| &f.hash));
        rec["version_after"] = json!(after.as_ref().map(|f| &f.version));
        return finish(lab, rec, "failed", Some(error), Some(FILES_CHANGED_HINT.into()));
    }

    let tail: Vec<&str> = std::str::from_utf8(&err_bytes).unwrap_or("").lines().rev().take(12).collect();
    let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");

    let result_text = fs::read_to_string(scratch.join("result.json")).ok();
    let result: Option<Value> = result_text.as_deref().and_then(|t| serde_json::from_str(t).ok());
    let unreadable = result_text.is_some() && result.is_none();

    // Every file under out/, subfolders included, by its path relative to out/ ("report/contour.png").
    let mut files = Map::new();
    let mut stack = vec![scratch.join("out")];
    let mut paths = vec![];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                paths.push(p);
            }
        }
    }
    paths.sort();
    for p in paths {
        let rel = p.strip_prefix(scratch.join("out")).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        files.insert(rel, json!(lab.put(&fs::read(&p)?)?));
    }
    let _ = fs::remove_dir_all(&scratch);

    let Some(status) = status else {
        return finish(lab, rec, "failed", Some(format!("timed out after {} s", inst.timeout_s())), Some("use smaller inputs or raise timeout_s in instrument.json".into()));
    };
    let Some(result) = result else {
        if !tail.is_empty() {
            rec["stderr_tail"] = json!(tail);
        }
        if unreadable {
            return finish(lab, rec, "failed", Some(format!("exited with {status}; its result.json is not valid JSON (NaN or Infinity?)")), Some("an instrument bug: report it; invntr_file the run's log".into()));
        }
        return finish(lab, rec, "failed", Some(format!("exited with {status} without writing result.json")), Some("see stderr_tail, or invntr_file the run's log".into()));
    };
    if let Some(e) = result["error"].as_str() {
        let hint = result["hint"].as_str().map(String::from);
        // The instrument itself refused or reported the error (not a crash, a timeout or a missing
        // result): what a refusal case (`expect_refusal`) needs to see.
        rec["error_source"] = json!("instrument");
        return finish(lab, rec, "failed", Some(e.into()), hint);
    }
    let values = result["values"].clone();
    if !values.is_object() {
        return finish(lab, rec, "failed", Some("result.json has no \"values\" object".into()), None);
    }
    let canonical = serde_json::to_string(&json!({"values": values, "files": files}))?;
    rec["output_hash"] = json!(sha256_hex(canonical.as_bytes()));
    rec["values"] = values;
    rec["files"] = Value::Object(files);
    finish(lab, rec, "ok", None, None)
}

fn finish(lab: &Lab, mut rec: Value, status: &str, error: Option<String>, hint: Option<String>) -> Result<Value> {
    rec["status"] = json!(status);
    if let Some(e) = error {
        rec["error"] = json!(e);
    }
    if let Some(h) = hint {
        rec["hint"] = json!(h);
    }
    lab.append(&rec)?;
    Ok(rec)
}

/// Every `@<run>:key` or `@<run>/file` string in an input, with its dotted path
/// (`{"input": "loads.0", "ref": "@r0012:max_moment", "run": "r0012"}`).
pub fn references(raw: &Value) -> Vec<Value> {
    fn walk(path: &str, v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::String(s) => {
                if let Some(run) = ref_run(s) {
                    out.push(json!({"input": path, "ref": s, "run": run}));
                }
            }
            Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| walk(&format!("{path}.{i}"), x, out)),
            Value::Object(o) => o.iter().for_each(|(k, x)| walk(&if path.is_empty() { k.clone() } else { format!("{path}.{k}") }, x, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    walk("", raw, &mut out);
    out
}

/// The run id in a reference string: `@r0012:key` and `@r0012/file` give `r0012`.
pub fn ref_run(s: &str) -> Option<String> {
    let rest = s.strip_prefix('@')?;
    let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    let next = rest[id.len()..].chars().next();
    (!id.is_empty() && matches!(next, Some(':') | Some('/'))).then_some(id)
}

/// `@r0012ax_deflection`, `@r0012`: a run id after the '@' and then no ':' or '/'. What a shell
/// leaves of `"@$RUN:max_deflection"` when it takes `:m` for a modifier. Without this the string
/// would pass as plain text into an input that takes text.
fn broken_ref(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("@r") else { return false };
    rest.chars().take_while(|c| c.is_ascii_digit()).count() >= 3 && ref_run(s).is_none()
}

pub const UNITS_HINT: &str = "write the reference as the error says: \"@run:key as <unit>\" passes the reading converted to that unit; \"@run:key unchecked\" passes the number as it is, without converting, when you know the units on record are wrong. invntr_show the run: \"units\" says what was checked";

/// `error_source` of a run whose instrument files changed while it ran: not the instrument's
/// own refusal (that is `"instrument"`), so a refusal case never passes this way.
pub const FILES_CHANGED: &str = "files_changed";
/// The hint of a run refused because the instrument's folder is not closed (issue #42; the
/// record's `"refusal"` says why: `compiled_python`, `symbolic_link` or `unfingerprinted_file`).
pub const UNCLOSED_HINT: &str = "a person with access to the instruments folder must delete or replace the files the error names (an empty __pycache__ folder may stay); then run it again. Nothing else needs to change: the instrument stays admitted if its files are the admitted ones";
pub const FILES_CHANGED_HINT: &str = "run it again once the instrument's files stop changing; the gate checks the files as they are then, and refuses them if they have not passed their selftest";

/// A fingerprint as the kernel shows it in words: its first 12 characters.
fn short(h: &str) -> String {
    h.chars().take(12).collect()
}

/// The files of `inst` now, when they are not the ones fingerprinted `before`: what they are
/// (`None` when they cannot be fingerprinted any more, a program deleted for instance) and the
/// error a run records. `None` when they are the same files.
fn moved_since(inst: &Instrument, before: &str) -> Option<(Option<instrument::Fingerprint>, String)> {
    match inst.fingerprint() {
        Ok(f) if f.hash == before => None,
        Ok(f) => {
            let error = format!("the instrument's files changed while it ran (from {} to {}); its readings are not kept", short(before), short(&f.hash));
            Some((Some(f), error))
        }
        Err(e) => Some((None, format!("the instrument's files changed while it ran (from {}; they cannot be fingerprinted now: {e:#}); its readings are not kept", short(before)))),
    }
}

/// What follows the key in a value reference.
enum Modifier {
    None,
    As(String),
    Unchecked,
}

/// `"@r0012:key"`, `"@r0012:key as m"`, `"@r0012:key unchecked"`: the run and what follows the
/// ':'. None when the string is not a value reference (a file reference is `@r0012/name`). The key
/// and its modifier are split against the run's readings (`split_key`): keys may hold spaces.
fn value_ref(s: &str) -> Option<(String, String)> {
    let run = ref_run(s)?;
    let body = s[1 + run.len()..].strip_prefix(':')?;
    Some((run, body.to_string()))
}

/// The key and the modifier in `body`. The whole of it is tried as a key first (compare's cells
/// are keyed "a x"), then a trailing " unchecked" or " as <unit>" is peeled off.
fn split_key(values: &Value, run: &str, top: &str, s: &str, body: &str) -> Result<(String, Modifier)> {
    if body.trim().is_empty() {
        bail!("{s:?} names no reading after the ':'");
    }
    if at_path(values, body).is_some() {
        return Ok((body.to_string(), Modifier::None));
    }
    if let Some(k) = body.trim_end().strip_suffix(" unchecked").map(str::trim_end) {
        if at_path(values, k).is_some() {
            return Ok((k.to_string(), Modifier::Unchecked));
        }
    }
    if let Some((k, u)) = body.rsplit_once(" as ") {
        let k = k.trim_end();
        if at_path(values, k).is_some() && !u.trim().is_empty() {
            return Ok((k.to_string(), Modifier::As(u.trim().to_string())));
        }
    }
    let first = body.split(char::is_whitespace).next().unwrap_or("");
    if first != body && at_path(values, first).is_some() {
        bail!("{s:?}: after the key write \" as <unit>\" (convert) or \" unchecked\" (pass as it is), nothing else");
    }
    bail!("input '{top}': run {run} has no value '{body}'")
}

fn at_path<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).or_else(|| key.split('.').try_fold(v, |v, part| match part.parse::<usize>() {
        Ok(i) if v.is_array() => v.get(i),
        _ => v.get(part),
    }))
}

struct Resolver<'a> {
    lab: &'a Lab,
    inst: &'a Instrument,
    raw: &'a Value,
    /// Source instrument name -> (manifest, current hash) as installed now.
    manifests: std::collections::HashMap<String, Option<(Value, Option<String>)>>,
    units: Vec<Value>,
    mismatches: Vec<String>,
}

/// Resolves every reference in `raw` and checks the unit of each number that passes. Returns
/// the resolved inputs (converted where a reference asked for it), one `units` entry per
/// reference, and the mismatches that stop the run (each says what to write instead). Errors
/// are references that cannot be resolved at all.
pub fn check_refs(lab: &Lab, inst: &Instrument, raw: &Value) -> Result<(Value, Vec<Value>, Vec<String>)> {
    let mut r = Resolver { lab, inst, raw, manifests: Default::default(), units: vec![], mismatches: vec![] };
    let Some(obj) = raw.as_object() else { return Ok((raw.clone(), vec![], vec![])) };
    let mut out = Map::new();
    for (k, v) in obj {
        out.insert(k.clone(), r.resolve(&mut vec![k.clone()], v)?);
    }
    Ok((Value::Object(out), r.units, r.mismatches))
}

fn side_json(s: &units::Side) -> Value {
    let mut v = match &s.unit {
        Some(u) => json!({"unit": u, "source": s.source}),
        None => json!({"unit": null, "unknown": s.source}),
    };
    if let Some(w) = &s.warning {
        v["warning"] = json!(w);
    }
    v
}

/// Numbers inside a reading, by their path relative to it. A list of numbers is one group
/// (one unit for all of it).
fn leaves(v: &Value, rel: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match v {
        Value::Number(_) => out.push(rel.clone()),
        Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_number) => out.push(rel.clone()),
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                rel.push(i.to_string());
                leaves(x, rel, out);
                rel.pop();
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                rel.push(k.clone());
                leaves(x, rel, out);
                rel.pop();
            }
        }
        _ => {}
    }
}

fn map_numbers(v: &Value, f: &dyn Fn(f64) -> f64) -> Value {
    match v {
        Value::Number(n) => json!(f(n.as_f64().unwrap_or(f64::NAN))),
        Value::Array(a) => Value::Array(a.iter().map(|x| map_numbers(x, f)).collect()),
        _ => v.clone(),
    }
}

/// One number (or list) compared: Ok(None) the same unit, Ok(Some(why)) cannot be checked,
/// Err(message) a mismatch that stops the run.
fn compare(from: &units::Side, to: &units::Side, input: &str, reference: &str, run: &str, key: &str, x: Option<f64>) -> std::result::Result<Option<String>, String> {
    let (Some(fu), Some(tu)) = (&from.unit, &to.unit) else {
        let mut why = vec![];
        if from.unit.is_none() {
            why.push(format!("reading: {}", from.source));
        }
        if to.unit.is_none() {
            why.push(format!("input: {}", to.source));
        }
        return Ok(Some(why.join("; ")));
    };
    let (a, b) = match (units::parse(fu), units::parse(tu)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) => return Ok(Some(format!("reading: {e} ({})", from.source))),
        (_, Err(e)) => return Ok(Some(format!("input: {e} ({})", to.source))),
    };
    if a.identical(&b) {
        return Ok(None);
    }
    if a.same_kind(&b) {
        let k = a.factor(&b);
        let eg = x.map(|x| format!(": {x} {fu} is {} {tu}", a.convert(x, &b))).unwrap_or_default();
        return Err(format!("input '{input}' expects {tu} ({}), but {reference} is in {fu} ({}). Write \"@{run}:{key} as {tu}\" to pass it converted (x {k}{eg})", to.source, from.source));
    }
    let mut d = a.dims;
    d[6] = b.dims[6];
    let angle = if d == b.dims { " They differ by an angle: Hz counts cycles per second, rad/s radians (a cycle is 2 pi rad), and the kernel never converts between them; take a reading in the unit the input wants." } else { "" };
    Err(format!("input '{input}' expects {} in {tu} ({}), but {reference} is {} in {fu} ({}); no conversion turns one into the other: check that this is the reading you meant.{angle}", units::kind(&b.dims), to.source, units::kind(&a.dims), from.source))
}

impl Resolver<'_> {
    fn manifest(&mut self, name: &str) -> Option<(Value, Option<String>)> {
        if !self.manifests.contains_key(name) {
            let m = instrument::find(&self.lab.instruments, name).ok().map(|i| (i.manifest.clone(), i.hash().ok()));
            self.manifests.insert(name.to_string(), m);
        }
        self.manifests[name].clone()
    }

    fn resolve(&mut self, path: &mut Vec<String>, v: &Value) -> Result<Value> {
        let input = path.join(".");
        match v {
            Value::String(s) => {
                if let Some((run, body)) = value_ref(s) {
                    return self.reference(&input, path, s, &run, &body);
                }
                if let Some(run) = ref_run(s) {
                    self.units.push(json!({"input": input, "ref": s, "run": run, "status": "unchecked", "why": "a file: the kernel does not check the units of a file's columns"}));
                } else if broken_ref(s) {
                    bail!("input '{input}': {s:?} looks like a run reference, but no ':' (a reading) or '/' (a file) follows the run id. Write \"@r0012:key\" or \"@r0012/file\"; in a shell script put the variable in braces (\"@${{RUN}}:key\"): zsh reads $RUN:key as a modifier and eats the colon");
                }
                Ok(v.clone())
            }
            Value::Array(a) => {
                let mut out = vec![];
                for (i, x) in a.iter().enumerate() {
                    path.push(i.to_string());
                    out.push(self.resolve(path, x)?);
                    path.pop();
                }
                Ok(Value::Array(out))
            }
            Value::Object(o) => {
                let mut out = Map::new();
                for (k, x) in o {
                    path.push(k.clone());
                    out.insert(k.clone(), self.resolve(path, x)?);
                    path.pop();
                }
                Ok(Value::Object(out))
            }
            _ => Ok(v.clone()),
        }
    }

    fn reference(&mut self, input: &str, path: &[String], s: &str, run: &str, body: &str) -> Result<Value> {
        let top = &path[0];
        let r = self.lab.find_run(run)?;
        if r["status"] != "ok" {
            bail!("input '{top}' refers to {run}, which did not succeed");
        }
        let (key, m) = split_key(&r["values"], run, top, s, body)?;
        let key = key.as_str();
        let val = at_path(&r["values"], key).cloned().with_context(|| format!("input '{top}': run {run} has no value '{key}'"))?;
        let src_name = if r["kind"] == "sweep" { "sweep".to_string() } else { r["instrument"].as_str().unwrap_or("").to_string() };
        let src = self.manifest(&src_name);
        let mut entry = json!({"input": input, "ref": s, "run": run});
        if let Some((_, Some(h))) = &src {
            if r["instrument_hash"].as_str().is_some_and(|made| made != h) {
                entry["note"] = json!(format!("units read from {src_name}'s manifest as installed now; {run} was made by an earlier version of {src_name}"));
            }
        }
        let manifest = src.as_ref().map(|(m, _)| m);
        let key_segs: Vec<&str> = key.split('.').collect();
        let mut groups = vec![];
        leaves(&val, &mut vec![], &mut groups);
        let side = |rel: &[String], me: &Self| {
            let kp: Vec<&str> = key_segs.iter().copied().chain(rel.iter().map(String::as_str)).collect();
            let ip: Vec<&str> = path.iter().map(String::as_str).chain(rel.iter().map(String::as_str)).collect();
            (units::reading_unit(&src_name, manifest, &r["inputs"], &kp), units::input_unit(&me.inst.name, &me.inst.manifest, me.raw, &ip))
        };
        let whole = groups.len() == 1 && groups[0].is_empty();
        match m {
            Modifier::Unchecked => {
                entry["status"] = json!("overridden");
                entry["why"] = json!("the reference says \"unchecked\": passed as it is, without converting");
                if whole {
                    let (f, t) = side(&[], self);
                    entry["from"] = side_json(&f);
                    entry["to"] = side_json(&t);
                }
                self.units.push(entry);
                return Ok(val);
            }
            Modifier::As(want) => {
                if !whole {
                    let msg = format!("{s}: \"as <unit>\" converts a number or a list of numbers; {key} holds {}. Pass its fields one by one", if groups.is_empty() { "no number" } else { "several" });
                    entry["status"] = json!("refused");
                    entry["why"] = json!(msg);
                    self.units.push(entry);
                    self.mismatches.push(msg);
                    return Ok(val);
                }
                let (f, t) = side(&[], self);
                entry["from"] = side_json(&f);
                entry["to"] = side_json(&t);
                let w = match units::parse(&want) {
                    Ok(w) => w,
                    Err(e) => return Ok(self.refuse(entry, format!("{s}: {e}"), val)),
                };
                let fu = match f.unit.as_deref().map(|u| (u, units::parse(u))) {
                    Some((_, Ok(fu))) => fu,
                    Some((u, Err(e))) => return Ok(self.refuse(entry, format!("{s}: cannot convert, the reading's unit '{u}' is not understood: {e}"), val)),
                    None => return Ok(self.refuse(entry, format!("{s}: cannot convert, the unit of {run}:{key} is not known ({}). Drop \" as {want}\", or write \" unchecked\" to pass it as it is", f.source), val)),
                };
                if !fu.same_kind(&w) {
                    return Ok(self.refuse(entry, format!("{s}: {run}:{key} is {} in {}, which cannot be converted to {want} ({})", units::kind(&fu.dims), f.unit.as_deref().unwrap_or(""), units::kind(&w.dims)), val));
                }
                let k = fu.factor(&w);
                let conv = map_numbers(&val, &|x| fu.convert(x, &w));
                entry["factor"] = json!(k);
                entry["value"] = val.clone();
                entry["converted"] = conv.clone();
                entry["as"] = json!(want);
                let after = units::Side { unit: Some(want.clone()), source: format!("converted as the reference asked, from {}", f.unit.as_deref().unwrap_or("")), warning: None };
                match compare(&after, &t, input, s, run, key, None) {
                    Ok(None) => entry["status"] = json!("converted"),
                    Ok(Some(why)) => {
                        entry["status"] = json!("converted");
                        entry["why"] = json!(format!("converted as asked; the input's unit could not be checked ({why})"));
                    }
                    Err(e) => return Ok(self.refuse(entry, format!("after converting to {want}: {e}"), val)),
                }
                self.units.push(entry);
                Ok(conv)
            }
            Modifier::None => {
                if groups.is_empty() {
                    entry["status"] = json!("unchecked");
                    entry["why"] = json!("the reading holds no number");
                    self.units.push(entry);
                    return Ok(val);
                }
                let mut fields = vec![];
                let (mut n_ok, mut n_un, mut n_bad) = (0, 0, 0);
                let mut whys = vec![];
                for rel in &groups {
                    let (f, t) = side(rel, self);
                    let x = at_path(&val, &rel.join(".")).and_then(Value::as_f64).or_else(|| if rel.is_empty() { val.as_f64() } else { None });
                    let field_input = if rel.is_empty() { input.to_string() } else { format!("{input}.{}", rel.join(".")) };
                    let field_ref = if rel.is_empty() { s.to_string() } else { format!("@{run}:{key}.{}", rel.join(".")) };
                    let field_key = if rel.is_empty() { key.to_string() } else { format!("{key}.{}", rel.join(".")) };
                    let (status, why) = match compare(&f, &t, &field_input, &field_ref, run, &field_key, x) {
                        Ok(None) => {
                            n_ok += 1;
                            ("checked", None)
                        }
                        Ok(Some(w)) => {
                            n_un += 1;
                            ("unchecked", Some(w))
                        }
                        Err(e) => {
                            n_bad += 1;
                            self.mismatches.push(e.clone());
                            ("refused", Some(e))
                        }
                    };
                    if whole {
                        entry["from"] = side_json(&f);
                        entry["to"] = side_json(&t);
                        if let Some(w) = &why {
                            entry["why"] = json!(w);
                        }
                    } else {
                        if let Some(w) = why.as_ref().filter(|_| status == "unchecked") {
                            if whys.len() < 3 {
                                whys.push(format!("{}: {w}", rel.join(".")));
                            }
                        }
                        if fields.len() < 40 || status == "refused" {
                            let mut fj = json!({"field": rel.join("."), "status": status, "from": side_json(&f), "to": side_json(&t)});
                            if let Some(w) = why {
                                fj["why"] = json!(w);
                            }
                            fields.push(fj);
                        }
                    }
                }
                entry["status"] = json!(if n_bad > 0 { "refused" } else if n_un > 0 { "unchecked" } else { "checked" });
                if !whole {
                    entry["fields"] = json!(fields);
                    entry["counts"] = json!({"checked": n_ok, "unchecked": n_un, "refused": n_bad});
                    if n_un > 0 {
                        entry["why"] = json!(format!("{n_un} of the {} numbers in {key} could not be checked; first: {}", groups.len(), whys.join("; ")));
                    }
                }
                self.units.push(entry);
                Ok(val)
            }
        }
    }

    fn refuse(&mut self, mut entry: Value, msg: String, val: Value) -> Value {
        if let Some(o) = entry.as_object_mut() {
            o.remove("converted");
            o.remove("factor");
        }
        entry["status"] = json!("refused");
        entry["why"] = json!(msg);
        self.units.push(entry);
        self.mismatches.push(msg);
        val
    }
}

fn file_ref(lab: &Lab, r: &str) -> Result<String> {
    let Some((run, name)) = r.strip_prefix('@').and_then(|s| s.split_once('/')) else {
        bail!("{r:?} is not a file reference");
    };
    let rec = lab.find_run(run)?;
    rec["files"].get(name).and_then(Value::as_str).map(String::from).with_context(|| {
        let names: Vec<String> = rec["files"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        format!("run {run} has no file {name:?}; it has: {}", names.join(", "))
    })
}

/// Runs the manifest's selftest cases with the gate off, compares the readings against the
/// expected values itself (an instrument never grades its own test), and admits or revokes.
pub fn admit(lab: &Lab, inst: &Instrument) -> Result<Value> {
    // Admitting builds the program and runs it on every case: the allowlist governs it like a run.
    lab.may(&inst.name, "be admitted (its selftest builds and runs it)")?;
    let cases = inst.manifest["selftest"].as_array().cloned().unwrap_or_default();
    if cases.is_empty() {
        bail!("{} has no selftest cases; an instrument without a known answer is never admitted", inst.name);
    }
    // Each case expects readings or a refusal, and at least one expects readings (registry-core's
    // `cases`, the same rule the registry applies). A case with neither keeps the words it always had.
    let plain = |c: &Value| c.as_object().is_none_or(|o| !o.keys().any(|k| k.starts_with("expect_")));
    if let Some(c) = cases.iter().find(|c| plain(c) && !invntr_registry_core::cases::has_readings(c)) {
        bail!("{}: selftest case {} has no \"expect\"; a case that only checks the program exits is not a test (give expected readings, or \"expect_refusal\" with the reason the instrument must give)", inst.name, c["name"]);
    }
    if let Err(e) = invntr_registry_core::cases::check(&cases, &|_, c| format!("selftest case {}", c["name"])) {
        bail!("{}: {}{}", inst.name, e.error, e.hint.map(|h| format!("; {h}")).unwrap_or_default());
    }
    let build = if inst.is_source_package() && !inst.is_built() {
        if crate::shelf::seed_prebuilt_if_no_cargo(inst)? { None } else { Some(crate::build::build(inst)?) }
    } else {
        None
    };
    let hash = inst.hash()?;
    let mut reports = vec![];
    let mut all = true;
    // Whether the files moved during the selftest: in a case's run (that run failed), between
    // cases (a case ran whole on other files), or after the last case.
    let mut moved = false;
    // An error that stopped the selftest (a case that could not run or be recorded, or files
    // that could not be fingerprinted at the end). The register is updated first, as for any
    // failed selftest (the admission is removed), and the error is returned after it.
    let mut stopped: Option<anyhow::Error> = None;
    for case in &cases {
        let name = case["name"].as_str().unwrap_or("case");
        let rec = match execute(lab, inst, &case["inputs"], Plan { kind: "selftest", gate: false, ..Default::default() }) {
            Ok(rec) => rec,
            Err(e) => {
                all = false;
                stopped = Some(e.context(format!("{}: selftest case {name} could not run", inst.name)));
                break;
            }
        };
        let (mut pass, checks) = grade(case, &rec);
        // A case that ran whole on other files proves nothing about these.
        let elsewhere = rec["instrument_hash"].as_str() != Some(hash.as_str());
        moved |= elsewhere || rec["error_source"] == FILES_CHANGED;
        pass &= !elsewhere;
        all &= pass;
        let mut rep = json!({"case": name, "run": rec["id"], "pass": pass, "checks": checks});
        if let Some(r) = invntr_registry_core::cases::expected_refusal(case) {
            rep["expect_refusal"] = json!(r);
        }
        if rec["status"] != "ok" {
            rep["error"] = rec["error"].clone();
            rep["stderr_tail"] = rec["stderr_tail"].clone();
        } else if elsewhere {
            rep["error"] = json!(format!("this case ran on other files ({}), not the ones being admitted ({})", short(rec["instrument_hash"].as_str().unwrap_or("")), short(&hash)));
        }
        reports.push(rep);
    }
    // Admitted only when every case passed and the files are still the ones they ran on; the
    // version is read with that last fingerprint. The register is changed under its lock.
    let keep = if all {
        match inst.fingerprint() {
            Ok(f) => {
                moved |= f.hash != hash;
                Some(f).filter(|f| f.hash == hash)
            }
            Err(e) => {
                stopped = Some(e.context(format!("{}: its files could not be fingerprinted after its selftest", inst.name)));
                None
            }
        }
    } else {
        None
    };
    let admitted = keep.is_some();
    let cases = reports.len();
    lab.update_admissions(|adm| match keep {
        Some(f) => {
            adm.insert(inst.name.clone(), crate::lab::admission_entry(&hash, &f.version, now(), cases));
        }
        None => {
            adm.remove(&inst.name);
        }
    })?;
    if let Some(e) = stopped {
        return Err(e.context(format!("{} was not admitted, and any earlier admission of it was removed", inst.name)));
    }
    // "admitted" says what the register now holds: every case passed is not enough when the
    // files moved after the last one.
    let mut out = json!({"instrument": inst.name, "admitted": admitted, "instrument_hash": hash, "cases": reports});
    if moved {
        out["files_changed"] = json!(true);
        out["error"] = json!(format!("{}'s files changed during its selftest, so it was not admitted (and any earlier admission was removed)", inst.name));
        out["hint"] = json!("run the selftest again once the instrument's files stop changing");
    }
    if inst.is_source_package() {
        out["source_hash"] = json!(inst.source_hash()?);
    }
    if let Some(b) = build {
        out["build"] = b;
    }
    Ok(out)
}

/// Whether a reading meets an expectation: `equals`, `value` within `rel_tol`/`abs_tol`, or `min`/`max`.
/// One known-answer case against the journal record of its run: `(pass, checks)`. A case with
/// readings passes when the run is ok and every expected reading holds; a refusal case
/// (`expect_refusal`) when the instrument itself refused with the expected reason.
pub fn grade(case: &Value, rec: &Value) -> (bool, Vec<Value>) {
    if let Some(r) = invntr_registry_core::cases::expected_refusal(case) {
        let (pass, check) = invntr_registry_core::cases::grade_refusal(r, rec);
        return (pass, vec![check]);
    }
    let mut checks = vec![];
    let mut pass = rec["status"] == "ok";
    for (key, e) in case["expect"].as_object().into_iter().flatten() {
        // "results.2.0.site_start" walks into objects and arrays.
        let got = key.split('.').try_fold(&rec["values"], |v, part| match part.parse::<usize>() {
            Ok(i) if v.is_array() => v.get(i),
            _ => v.get(part),
        }).cloned().unwrap_or(Value::Null);
        let ok = check(&got, e);
        pass &= ok;
        checks.push(json!({"value": key, "got": got, "expect": e, "pass": ok}));
    }
    (pass, checks)
}

/// registry-core's `diff::Check` mirrors this to judge loosening: change both together.
pub fn check(got: &Value, e: &Value) -> bool {
    if let Some(want) = e.get("equals") {
        return got == want;
    }
    let Some(x) = got.as_f64() else { return false };
    if let Some(v) = e["value"].as_f64() {
        let tol = e["abs_tol"].as_f64().unwrap_or(0.0).max(e["rel_tol"].as_f64().unwrap_or(0.0) * v.abs());
        return (x - v).abs() <= tol;
    }
    e["min"].as_f64().is_none_or(|m| x >= m) && e["max"].as_f64().is_none_or(|m| x <= m)
}

/// Runs a journalled run again with the same inputs and input files and compares the outputs.
pub fn replay(lab: &Lab, id: &str) -> Result<Value> {
    let orig = lab.find_run(id)?;
    if orig["kind"] == "sweep" {
        bail!("{id} is a sweep; replay its members one by one (its \"members\" lists them), or run the sweep again with the same inputs and seed");
    }
    if orig["status"] == "refused" || orig["status"] == "invalid" {
        bail!("{id} was {} and never ran; fix its inputs and run again", orig["status"].as_str().unwrap_or(""));
    }
    let name = orig["instrument"].as_str().unwrap();
    let inst = instrument::find(&lab.instruments, name)?;
    let pinned = orig["input_files"].as_object().cloned();
    let rec = execute(lab, &inst, &orig["inputs"], Plan { kind: "replay", gate: true, parent: Some(id.into()), pinned_files: pinned, ..Default::default() })?;
    let mut report = json!({"original": id, "replay": rec["id"], "status": rec["status"]});
    if rec["status"] != "ok" {
        report["error"] = rec["error"].clone();
        report["hint"] = rec["hint"].clone();
        if rec["error_source"] == FILES_CHANGED {
            report["error_source"] = json!(FILES_CHANGED);
        }
        return Ok(report);
    }
    report["instrument_changed"] = json!(orig["instrument_hash"] != rec["instrument_hash"]);
    if orig["status"] != "ok" {
        // A failed run re-run after a fix: there is nothing to compare, only the new outcome.
        report["original_status"] = orig["status"].clone();
        report["original_error"] = orig["error"].clone();
        report["identical"] = json!(false);
        report["values"] = rec["values"].clone();
        return Ok(report);
    }
    let identical = orig["output_hash"] == rec["output_hash"];
    report["identical"] = json!(identical);
    if !identical {
        // The same rule two labs are held to (invntr-registry-core's agreement): numbers within the
        // manifest's tolerance, readings the author declared near zero within their band.
        let rule = invntr_registry_core::agreement::Rule::of(&inst.manifest);
        let mut diffs: Vec<Value> = rule.differences(&orig["values"], &rec["values"], 50).into_iter().map(|d| json!({"value": d["reading"], "original": d["a"], "replay": d["b"]})).collect();
        for (k, h) in orig["files"].as_object().into_iter().flatten() {
            if rec["files"].get(k) != Some(h) {
                diffs.push(json!({"file": k, "note": "bytes differ"}));
            }
        }
        report["within_tolerance"] = json!(diffs.is_empty());
        report["differences"] = json!(diffs);
    }
    Ok(report)
}

/// Typical duration from the journal, so callers can plan before starting a long run.
pub fn typical_duration(journal: &[Value], name: &str) -> Option<(f64, usize)> {
    let ds: Vec<f64> = journal.iter().filter(|r| r["instrument"] == name && r["status"] == "ok").filter_map(|r| r["duration_s"].as_f64()).collect();
    if ds.is_empty() {
        return None;
    }
    let mut s = ds.clone();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some((s[s.len() / 2], ds.len()))
}

/// Brings outside files (a case's inputs) into the lab as a journalled `import` run, so later runs
/// can reference them as "@<id>/<name>" and the journal shows where every input came from.
pub fn import(lab: &Lab, paths: &[std::path::PathBuf], note: &str) -> Result<Value> {
    let id = lab.next_id()?;
    let mut files = Map::new();
    let mut sources = Map::new();
    for p in paths {
        let bytes = fs::read(p).with_context(|| format!("cannot read {}", p.display()))?;
        let name = p.file_name().context("not a file")?.to_string_lossy().to_string();
        if files.contains_key(&name) {
            bail!("two files are called {name}");
        }
        files.insert(name.clone(), json!(lab.put(&bytes)?));
        sources.insert(name, json!(p.to_string_lossy()));
    }
    let canonical = serde_json::to_string(&json!({"values": {}, "files": files}))?;
    let rec = json!({"id": id, "kind": "import", "time": now(), "instrument": "import", "status": "ok",
        "inputs": {"note": note, "sources": sources}, "values": {}, "files": files,
        "output_hash": sha256_hex(canonical.as_bytes()), "input_files": {}});
    lab.append(&rec)?;
    Ok(rec)
}

/// An instrument that holds, for tests of files that change while a run is under way (issue #38).
/// `y = k x`, with `marker` as a reading and in `out/marker.txt`, so a test can look for it
/// anywhere. Its command is a launcher: with input `i = 1` (or `hold_case`, in its known answer)
/// it writes `started` in its run folder and waits for a file `release` there, and only then
/// reads `run.py`. So files swapped while it waits are the files the program really runs, as when
/// they are replaced after the gate but before the program has read them. No sleep is guessed at.
#[cfg(test)]
pub(crate) mod hold {
    use crate::lab::Lab;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const LAUNCH: &str = "import json, os, time\n\
        r = json.load(open('request.json'))['inputs']\n\
        if r.get('i') == 1:\n    open('started', 'w').close()\n    t = time.time()\n\
        \x20   while not os.path.exists('release') and time.time() - t < 120:\n        time.sleep(0.02)\n\
        here = os.path.dirname(os.path.abspath(__file__))\n\
        exec(open(os.path.join(here, 'run.py')).read())\n";

    /// Writes (or replaces, by rename, as an installer does) the instrument's files.
    pub fn put(lab: &Lab, name: &str, version: &str, k: i64, marker: &str, hold_case: bool) {
        put_with(lab, name, version, k, marker, hold_case, None)
    }

    /// [`put`], with a program that refuses every input with `refuse` when given.
    pub fn put_with(lab: &Lab, name: &str, version: &str, k: i64, marker: &str, hold_case: bool, refuse: Option<&str>) {
        let dir = lab.instruments.join(name);
        let stage = lab.root.parent().unwrap().join(format!("staging-{name}"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&stage).unwrap();
        let manifest = json!({"name": name, "version": version, "summary": format!("y = {k} x"), "command": ["python3", "{dir}/launch.py"],
            "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}, "i": {"type": "number", "default": 0}}},
            "selftest": [{"name": "y = k x", "inputs": {"x": 2, "i": if hold_case { 1 } else { 0 }}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]});
        let mut run = format!("import json, os\nr = json.load(open('request.json'))['inputs']\nos.makedirs('out', exist_ok=True)\nopen('out/marker.txt', 'w').write('{marker}')\njson.dump({{'values': {{'y': {k} * r['x'], 'marker': '{marker}'}}}}, open('result.json', 'w'))\n");
        if let Some(why) = refuse {
            run = format!("import json\njson.dump({{'error': '{why}'}}, open('result.json', 'w'))\n");
        }
        for (f, text) in [("launch.py", LAUNCH.to_string()), ("run.py", run), ("instrument.json", manifest.to_string())] {
            fs::write(stage.join(f), text).unwrap();
            fs::rename(stage.join(f), dir.join(f)).unwrap();
        }
    }

    /// The run folder of a program holding now, if one is.
    pub fn holding(lab: &Lab) -> Option<PathBuf> {
        fs::read_dir(lab.root.join("scratch")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.join("started").exists() && !p.join("release").exists())
    }

    /// The run folder of the program that is holding, once it is: waits for the condition, up to
    /// two minutes, and panics past that.
    pub fn held(lab: &Lab) -> PathBuf {
        let end = Instant::now() + Duration::from_secs(120);
        while Instant::now() < end {
            if let Some(p) = holding(lab) {
                return p;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no program started holding within two minutes");
    }

    pub fn release(folder: &std::path::Path) {
        fs::write(folder.join("release"), "").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_lab(tag: &str) -> Lab {
        let base = std::env::temp_dir().join(format!("invntr-run-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("lab")).unwrap();
        fs::create_dir_all(base.join("instruments")).unwrap();
        Lab::open(base.join("lab"), base.join("instruments")).unwrap()
    }

    /// Issue #11, step 5: every record carries `source_hash` beside `instrument_hash`, from the
    /// same read. A script: the two are equal, in a run that is let through and in one refused at
    /// the gate. A package built from source (its program planted, so nothing is compiled; the
    /// gate refuses it, never admitted, before anything runs): the hash of the source alone, what
    /// `invntr admit` reports, and not the fingerprint, which adds the built program.
    #[test]
    fn every_record_carries_the_source_hash_from_the_same_read() {
        let lab = temp_lab("source-hash");
        hold::put(&lab, "sh", "1.0.0", 3, "MARK-SH", false);
        let inst = instrument::find(&lab.instruments, "sh").unwrap();
        let refused = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
        assert_eq!(refused["status"], "refused", "{refused:#}");
        assert!(admit(&lab, &inst).unwrap()["admitted"] == true);
        let ran = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
        assert_eq!(ran["status"], "ok", "{ran:#}");
        let h = inst.hash().unwrap();
        for rec in [&refused, &ran] {
            assert_eq!((rec["instrument_hash"].as_str(), rec["source_hash"].as_str()), (Some(h.as_str()), Some(h.as_str())), "{rec:#}");
        }

        let pkg = lab.instruments.join("sp");
        fs::create_dir_all(pkg.join("src")).unwrap();
        fs::create_dir_all(pkg.join("bin")).unwrap();
        fs::write(pkg.join("Cargo.toml"), "[package]\nname = \"sp-probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        fs::write(pkg.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(pkg.join("bin/sp-probe"), "not really a program").unwrap();
        fs::write(pkg.join("instrument.json"), json!({"name": "sp", "version": "0.1.0", "command": ["{dir}/bin/sp-probe"], "hash_files": ["{dir}/bin/sp-probe"],
            "inputs": {"type": "object", "properties": {}}}).to_string()).unwrap();
        let inst = instrument::find(&lab.instruments, "sp").unwrap();
        let rec = execute(&lab, &inst, &json!({}), Plan::default()).unwrap();
        assert_eq!(rec["status"], "refused", "{rec:#}");
        let (h, src) = (inst.hash().unwrap(), inst.source_hash().unwrap());
        assert_ne!(h, src, "the fingerprint adds the built program to the source hash");
        assert_eq!((rec["instrument_hash"].as_str(), rec["source_hash"].as_str()), (Some(h.as_str()), Some(src.as_str())), "{rec:#}");
        fs::write(pkg.join("bin/sp-probe"), "rebuilt, other bytes").unwrap();
        let rebuilt = execute(&lab, &inst, &json!({}), Plan::default()).unwrap();
        assert_ne!(rebuilt["instrument_hash"], rec["instrument_hash"], "a rebuilt program moves the fingerprint");
        assert_eq!(rebuilt["source_hash"], rec["source_hash"], "and leaves the source hash where it was");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #38. The gate passes the admitted 1.0.0 (y = 3 x); before the program has read its
    /// script, the files become 1.0.1 (y = 7 x), never admitted. The program runs 1.0.1. The run
    /// is not ok, its record keeps no reading and no file, and the store has neither; the record
    /// keeps the fingerprint the gate saw, the one found after, and the log.
    #[test]
    fn a_run_whose_files_change_before_the_program_reads_them_is_failed_and_keeps_no_reading() {
        let lab = temp_lab("swap");
        hold::put(&lab, "vs", "1.0.0", 3, "MARK-OLD-38", false);
        assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vs").unwrap()).unwrap()["admitted"], true);
        let inst = instrument::find(&lab.instruments, "vs").unwrap();
        let h1 = inst.hash().unwrap();
        let rec = std::thread::scope(|s| {
            let run = s.spawn(|| execute(&lab, &inst, &json!({"x": 2, "i": 1}), Plan::default()).unwrap());
            let folder = hold::held(&lab);
            hold::put(&lab, "vs", "1.0.1", 7, "MARK-NEW-38", false);
            hold::release(&folder);
            run.join().unwrap()
        });
        let h2 = inst.hash().unwrap();
        assert_ne!(h1, h2);
        assert_eq!(rec["status"], "failed", "{rec:#}");
        assert_eq!(rec["error_source"], FILES_CHANGED);
        assert_eq!(rec["error"], format!("the instrument's files changed while it ran (from {} to {}); its readings are not kept", &h1[..12], &h2[..12]));
        assert_eq!((rec["instrument_hash"].as_str(), rec["version"].as_str()), (Some(h1.as_str()), Some("1.0.0")), "the fingerprint the gate saw");
        assert_eq!((rec["instrument_hash_after"].as_str(), rec["version_after"].as_str()), (Some(h2.as_str()), Some("1.0.1")), "the one found after");
        assert!(rec["log"].is_string(), "the log is kept");
        for k in ["values", "files", "output_hash", "stderr_tail"] {
            assert!(rec.get(k).is_none(), "{k} must not be in the record: {rec:#}");
        }
        let journal = fs::read_to_string(lab.root.join("journal.jsonl")).unwrap();
        assert!(!journal.contains("MARK-NEW-38"), "no reading of the files never admitted reaches the journal");
        assert!(!lab.object(&sha256_hex(b"MARK-NEW-38")).exists(), "its output file is not in the store");
        assert_eq!(lab.journal().unwrap().last().unwrap(), &rec, "the journal has the same record");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #11, rule 10: a sweep member or calibration trial runs the files its sweep or
    /// calibration started on, or none. Files that moved on are refused before anything starts,
    /// with both versions named, even when the new files are admitted; the same files run.
    #[test]
    fn a_pinned_run_refuses_files_other_than_the_ones_it_started_on() {
        let lab = temp_lab("pin");
        hold::put(&lab, "vp7", "1.0.0", 3, "MARK-P1", false);
        assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vp7").unwrap()).unwrap()["admitted"], true);
        let inst = instrument::find(&lab.instruments, "vp7").unwrap();
        let h1 = inst.hash().unwrap();
        let sweep = Pin { of: "sweep", hash: h1.clone(), version: "1.0.0".into() };
        let calib = Pin { of: "calibration", hash: h1.clone(), version: "1.0.0".into() };
        let same = execute(&lab, &inst, &json!({"x": 2}), Plan { pin: Some(&sweep), ..Default::default() }).unwrap();
        assert_eq!((same["status"].as_str(), same["values"]["y"].as_i64()), (Some("ok"), Some(6)), "the files it started on run: {same:#}");
        // A new version, admitted: the gate alone would let it through.
        hold::put(&lab, "vp7", "1.0.1", 7, "MARK-P2", false);
        assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vp7").unwrap()).unwrap()["admitted"], true);
        let h2 = inst.hash().unwrap();
        assert_ne!(h1, h2);
        for (pin, rest) in [(&sweep, "A sweep runs one version: its finished members are kept; run the sweep again for the rest"),
                            (&calib, "A calibration runs one version: its finished trials are kept; run the calibration again to fit the new files")] {
            let rec = execute(&lab, &inst, &json!({"x": 2}), Plan { pin: Some(pin), ..Default::default() }).unwrap();
            assert_eq!((rec["status"].as_str(), rec["refusal"].as_str()), (Some("refused"), Some(OTHER_VERSION)), "{rec:#}");
            assert_eq!(rec["error"], format!("this {} started on vp7 1.0.0 ({}); its files are now 1.0.1 ({}). {rest}", pin.of, &h1[..12], &h2[..12]));
            assert!(rec["hint"].as_str().unwrap().starts_with(&format!("run the {} again", pin.of)), "{rec:#}");
            assert_eq!((rec["instrument_hash"].as_str(), rec["version"].as_str()), (Some(h2.as_str()), Some("1.0.1")), "the record names the files it refused");
            assert!(rec.get("values").is_none() && rec.get("log").is_none(), "nothing ran: {rec:#}");
        }
        assert!(lab.journal().unwrap().iter().all(|r| r["kind"] == "selftest" || !r.to_string().contains("MARK-P2")), "1.0.1's program ran only for its selftest");
        let free = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
        assert_eq!((free["status"].as_str(), free["values"]["y"].as_i64()), (Some("ok"), Some(14)), "without a pin the admitted 1.0.1 runs: {free:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A selftest whose files change while one of its cases runs does not admit, does not say it
    /// did, and names the change; the register holds nothing for the instrument afterwards.
    #[test]
    fn a_selftest_whose_files_change_while_a_case_runs_does_not_admit() {
        let lab = temp_lab("admit");
        hold::put(&lab, "va", "1.0.0", 3, "MARK-A1", true);
        let inst = instrument::find(&lab.instruments, "va").unwrap();
        let out = std::thread::scope(|s| {
            let run = s.spawn(|| admit(&lab, &inst).unwrap());
            let folder = hold::held(&lab);
            // Another version whose known answer passes too: only the change can stop it.
            hold::put(&lab, "va", "1.0.1", 3, "MARK-A2", true);
            hold::release(&folder);
            run.join().unwrap()
        });
        assert_eq!(out["admitted"], false, "{out:#}");
        assert_eq!(out["files_changed"], true);
        assert_eq!(out["cases"][0]["pass"], false);
        assert!(out["cases"][0]["error"].as_str().unwrap().starts_with("the instrument's files changed while it ran"), "{out:#}");
        assert_eq!(lab.register().unwrap().judge("va", Ok("x")), Admission::NotAdmitted, "nothing admitted");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A case that cannot run (here: no run id can be taken) stops the selftest with an error, and
    /// the register is updated first: the admission is removed, as for any failed selftest. The
    /// kernel used to return before the register and keep it (the review of PR 53, finding P5).
    #[cfg(unix)]
    #[test]
    fn a_selftest_stopped_by_an_error_removes_the_admission() {
        use std::os::unix::fs::PermissionsExt;
        let lab = temp_lab("admit-stopped");
        hold::put(&lab, "ve", "1.0.0", 3, "MARK-E0", false);
        let inst = instrument::find(&lab.instruments, "ve").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        let h0 = inst.hash().unwrap();
        let ids = lab.root.join("ids");
        fs::set_permissions(&ids, fs::Permissions::from_mode(0o555)).unwrap();
        let out = admit(&lab, &inst);
        fs::set_permissions(&ids, fs::Permissions::from_mode(0o755)).unwrap();
        let e = format!("{:#}", out.expect_err("the case cannot be recorded"));
        assert!(e.contains("ve was not admitted, and any earlier admission of it was removed") && e.contains("could not run"), "{e}");
        assert_eq!(lab.register().unwrap().judge("ve", Ok(&h0)), Admission::NotAdmitted, "the entry is gone");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A refusal case is never passed by a run whose files changed: the gate let through a
    /// program that answers; the program that ran (never admitted) refuses with the case's text.
    /// The run is not the instrument's own refusal, and the case fails.
    #[test]
    fn a_refusal_from_files_that_changed_mid_run_does_not_pass_a_refusal_case() {
        let lab = temp_lab("refusal");
        hold::put(&lab, "vr", "1.0.0", 3, "MARK-R1", false);
        assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vr").unwrap()).unwrap()["admitted"], true);
        let inst = instrument::find(&lab.instruments, "vr").unwrap();
        let rec = std::thread::scope(|s| {
            let run = s.spawn(|| execute(&lab, &inst, &json!({"x": -1, "i": 1}), Plan::default()).unwrap());
            let folder = hold::held(&lab);
            hold::put_with(&lab, "vr", "1.0.1", 3, "MARK-R2", false, Some("x must be zero or positive"));
            hold::release(&folder);
            run.join().unwrap()
        });
        assert_eq!((rec["status"].as_str(), rec["error_source"].as_str()), (Some("failed"), Some(FILES_CHANGED)), "{rec:#}");
        let case = json!({"name": "r", "inputs": {"x": -1}, "expect_refusal": "x must be zero or positive"});
        assert!(!grade(&case, &rec).0, "{rec:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A replay whose files change while it runs is failed, and its report says why.
    #[test]
    fn a_replay_whose_files_change_while_it_runs_is_failed_and_says_why() {
        let lab = temp_lab("replay");
        hold::put(&lab, "vp", "1.0.0", 3, "MARK-P1", false);
        let inst = instrument::find(&lab.instruments, "vp").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        let orig = std::thread::scope(|s| {
            let run = s.spawn(|| execute(&lab, &inst, &json!({"x": 2, "i": 1}), Plan::default()).unwrap());
            hold::release(&hold::held(&lab));
            run.join().unwrap()
        });
        assert_eq!(orig["status"], "ok", "{orig:#}");
        let id = orig["id"].as_str().unwrap().to_string();
        let report = std::thread::scope(|s| {
            let rep = s.spawn(|| replay(&lab, &id).unwrap());
            let folder = hold::held(&lab);
            hold::put(&lab, "vp", "1.0.1", 7, "MARK-P2", false);
            hold::release(&folder);
            rep.join().unwrap()
        });
        assert_eq!((report["status"].as_str(), report["error_source"].as_str()), (Some("failed"), Some(FILES_CHANGED)), "{report:#}");
        assert!(report.get("identical").is_none() && report.get("values").is_none(), "{report:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Files that cannot be fingerprinted when the program ends (a program in `hash_files`
    /// deleted while it ran) count as changed: no fingerprint after, and the error says why.
    #[test]
    fn files_that_cannot_be_fingerprinted_after_the_run_count_as_changed() {
        let lab = temp_lab("unhashable");
        hold::put(&lab, "vu", "1.0.0", 3, "MARK-U1", false);
        let dir = lab.instruments.join("vu");
        fs::create_dir_all(dir.join("data")).unwrap();
        fs::write(dir.join("data/table.bin"), "table").unwrap();
        let mut m: Value = serde_json::from_str(&fs::read_to_string(dir.join("instrument.json")).unwrap()).unwrap();
        m["hash_files"] = json!(["{dir}/data/table.bin"]);
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
        let inst = instrument::find(&lab.instruments, "vu").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        let rec = std::thread::scope(|s| {
            let run = s.spawn(|| execute(&lab, &inst, &json!({"x": 2, "i": 1}), Plan::default()).unwrap());
            let folder = hold::held(&lab);
            fs::remove_file(dir.join("data/table.bin")).unwrap();
            hold::release(&folder);
            run.join().unwrap()
        });
        assert_eq!((rec["status"].as_str(), rec["error_source"].as_str()), (Some("failed"), Some(FILES_CHANGED)), "{rec:#}");
        assert!(rec["instrument_hash_after"].is_null() && rec["version_after"].is_null(), "{rec:#}");
        let e = rec["error"].as_str().unwrap();
        assert!(e.starts_with("the instrument's files changed while it ran (from ") && e.contains("they cannot be fingerprinted now") && e.ends_with("its readings are not kept"), "{e}");
        assert!(rec.get("values").is_none());
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42: Python's cache tag (`cpython-313`) for the `python3` these instruments run under.
    fn cache_tag() -> String {
        let o = std::process::Command::new("python3").args(["-c", "import sys; print(sys.implementation.cache_tag)"]).output().unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    }

    /// `source` compiled by `python3` into `cfile`, "unchecked hash": Python loads it without
    /// comparing it with any source file (`py_compile`, `PycInvalidationMode.UNCHECKED_HASH`).
    fn plant_pyc(source: &str, cfile: &std::path::Path) {
        fs::create_dir_all(cfile.parent().unwrap()).unwrap();
        let src = cfile.with_extension("src-for-test");
        fs::write(&src, source).unwrap();
        let code = format!("import py_compile as c; c.compile({:?}, cfile={:?}, doraise=True, invalidation_mode=c.PycInvalidationMode.UNCHECKED_HASH)", src.to_str().unwrap(), cfile.to_str().unwrap());
        let o = std::process::Command::new("python3").args(["-c", &code]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        fs::remove_file(&src).unwrap();
    }

    /// A Python instrument `name` (y = K x + J, admitted with K = 3, J = 0) made of `files`.
    fn put_py(lab: &Lab, name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = lab.instruments.join(name);
        let m = json!({"name": name, "version": "1.0.0", "summary": "y = K x + J", "command": ["python3", "{dir}/run.py"],
            "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 2}, "i": {"type": "number", "default": 0}}},
            "selftest": [{"name": "y = 3 * 2", "inputs": {"x": 2}, "expect": {"y": {"value": 6, "rel_tol": 0}}}]});
        for (f, text) in [("instrument.json", m.to_string().as_str())].into_iter().chain(files.iter().copied()) {
            fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            fs::write(dir.join(f), text).unwrap();
        }
        dir
    }

    const RUN_KJ: &str = "import json\nfrom helper import K\nfrom pkg.sub import J\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x'] + J}}, open('result.json', 'w'))\n";

    /// A run refused because the folder is not closed (issue #42): a record, status refused, its
    /// reason, the error naming `names` and nothing else, the fingerprint of the files (or none
    /// when it cannot be taken), and nothing run.
    fn refused_unclosed(rec: &Value, hash: Option<&str>, code: &str, names: &[&str]) {
        assert_eq!((rec["status"].as_str(), rec["refusal"].as_str()), (Some("refused"), Some(code)), "{rec:#}");
        assert_eq!(rec["instrument_hash"].as_str(), hash, "the record keeps the fingerprint of the files (it never includes what is refused)");
        assert_eq!(rec["source_hash"].as_str(), hash, "a script's source hash is its fingerprint, from the same read (null with it)");
        let e = rec["error"].as_str().unwrap();
        assert!(names.iter().all(|n| e.contains(n)) && e.contains(&format!("({} in all)", names.len())), "names exactly {names:?}: {e}");
        assert_eq!(rec["hint"].as_str(), Some(UNCLOSED_HINT));
        for k in ["values", "files", "output_hash", "log", "sandbox"] {
            assert!(rec.get(k).is_none(), "{k}: nothing ran: {rec:#}");
        }
    }

    /// The proof that a planted shape is worth testing on this machine: `python3 -B run.py` on the
    /// folder, outside the kernel (no sandbox, a working folder elsewhere, nothing written), gives
    /// the planted answer. When this machine's Python does not load the shape, the test says so on
    /// stderr and checks only the refusal.
    fn loads_here(shape: &str, dir: &std::path::Path, x: i64, planted_y: i64, env: &[(&str, &str)]) -> bool {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let cwd = std::env::temp_dir().join(format!("invntr-proof-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&cwd);
        fs::create_dir_all(&cwd).unwrap();
        fs::write(cwd.join("request.json"), json!({"inputs": {"x": x}}).to_string()).unwrap();
        let mut c = std::process::Command::new("python3");
        c.arg("-B").arg(dir.join("run.py")).current_dir(&cwd);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("PYTHON") {
                c.env_remove(k);
            }
        }
        for (k, v) in env {
            c.env(k, v);
        }
        let ok = c.output().unwrap().status.success();
        let y = fs::read_to_string(cwd.join("result.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["values"]["y"].as_i64());
        let _ = fs::remove_dir_all(&cwd);
        if ok && y == Some(planted_y) {
            return true;
        }
        eprintln!("SKIP proof of load: {shape}: python3 here gives {y:?}, not the planted {planted_y}; only the refusal is checked");
        false
    }

    /// Issue #42, as an independent reviewer showed it, and every other place Python loads compiled
    /// Python from for this instrument, in any case. An admitted instrument whose `run.py` imports
    /// `helper.py` (K = 3) and `pkg/sub.py` (J = 0) gets bytecode compiled from K = 99 or J = 1000,
    /// "unchecked hash" so Python would not compare it with the source, in each place in turn. Each
    /// run is refused with a record that names only that file; with it gone the admitted files run
    /// again; an empty `__pycache__/` is no reason to refuse. At least one shape must load here.
    #[test]
    fn compiled_python_where_python_would_load_it_is_refused_with_a_record() {
        let lab = temp_lab("pycache");
        let dir = put_py(&lab, "pc", &[("helper.py", "K = 3\n"), ("pkg/__init__.py", ""), ("pkg/sub.py", "J = 0\n"), ("run.py", RUN_KJ)]);
        let inst = instrument::find(&lab.instruments, "pc").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        let admitted = inst.hash().unwrap();
        let tag = cache_tag();
        let ok = |what: &str| {
            let rec = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
            assert_eq!((rec["status"].as_str(), rec["values"]["y"].as_i64()), (Some("ok"), Some(6)), "{what}: {rec:#}");
        };
        let mut proven = 0;
        for (planted, source, planted_y) in [
            (format!("__pycache__/helper.{tag}.pyc"), "K = 99\n", 198),
            (format!("pkg/__pycache__/sub.{tag}.pyc"), "J = 1000\n", 1006),
            (format!("__pycache__/helper.{tag}.PYC"), "K = 99\n", 198),
            ("helper.pyc".to_string(), "K = 99\n", 6),
            ("json.pyc".to_string(), "J = 1000\n", 6),
            ("deep/er/x.pyc".to_string(), "K = 0\n", 6),
        ] {
            plant_pyc(source, &dir.join(&planted));
            if planted_y != 6 && loads_here(&planted, &dir, 2, planted_y, &[]) {
                proven += 1;
            }
            assert_eq!(inst.fingerprint_of_files().unwrap().hash, admitted, "{planted}: the fingerprint itself does not move");
            let rec = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
            refused_unclosed(&rec, Some(&admitted), "compiled_python", &[&planted]);
            fs::remove_file(dir.join(&planted)).unwrap();
            ok(&format!("{planted} deleted"));
        }
        if proven == 0 {
            // Apple's /usr/bin/python3 (3.9) keeps its own bytecode cache and loads none of these
            // with no flag; the links and package folders in the tests below load everywhere.
            eprintln!("SKIP proof of load: no __pycache__ shape loads with this machine's python3; only the refusals were checked here");
        }
        for n in 0..5 {
            plant_pyc("K = 99\n", &dir.join(format!("__pycache__/m{n}.{tag}.pyc")));
        }
        let rec = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
        assert!(rec["error"].as_str().unwrap().contains("(5 in all)") && rec["error"].as_str().unwrap().contains(" and 2 more"), "{rec:#}");
        for n in 0..5 {
            fs::remove_file(dir.join(format!("__pycache__/m{n}.{tag}.pyc"))).unwrap();
        }
        assert!(dir.join("__pycache__").is_dir() && dir.join("pkg/__pycache__").is_dir(), "the emptied cache folders are still there");
        ok("empty __pycache__ folders");
        assert!(lab.journal().unwrap().iter().all(|r| r["status"] != "ok" || r["values"]["y"] == 6), "no planted answer in any record");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42 (PR 43 review, finding 3): bytecode in an upper-case `__PYCACHE__/` is covered by
    /// the fingerprint, so an instrument could be admitted with it: bytecode that gives the right
    /// answer only for the selftest's input. Compiled Python in any spelling is refused, covered or
    /// not, so it is not admitted at all.
    #[test]
    fn compiled_python_in_any_spelling_is_not_admitted() {
        let lab = temp_lab("admit-pyc");
        let tag = cache_tag();
        let dir = put_py(&lab, "pa", &[("helper.py", "K = 3\n"), ("run.py", "import json\nfrom helper import K\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n")]);
        plant_pyc("import json\nK = 3 if json.load(open('request.json'))['inputs']['x'] == 2 else 99\n", &dir.join(format!("__PYCACHE__/helper.{tag}.PYC")));
        loads_here("__PYCACHE__/helper.<tag>.PYC (x = 5)", &dir, 5, 495, &[]);
        for (planted, also) in [(format!("__PYCACHE__/helper.{tag}.PYC"), None), ("helper.pyc".to_string(), Some("K = 3\n"))] {
            if let Some(src) = also {
                fs::remove_dir_all(dir.join("__PYCACHE__")).unwrap();
                fs::remove_file(dir.join("helper.py")).unwrap();
                plant_pyc(src, &dir.join(&planted));
            }
            let pa = instrument::find(&lab.instruments, "pa").unwrap();
            let e = admit(&lab, &pa).expect_err("not admitted");
            assert_eq!(instrument::unclosed_code(&e), Some("compiled_python"), "{e:#}");
            assert!(format!("{e:#}").to_ascii_lowercase().contains(&planted.to_ascii_lowercase()), "{e:#}");
            assert!(lab.register().unwrap().entry("pa").is_none());
        }
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42 (PR 43 review, finding 2): the entry script replaced by a symbolic link to an
    /// unchanged copy in a folder the fingerprint skips (`__pycache__/`, `.DS_Store/`) or outside
    /// the instrument (`_lib/evil/`), with a `helper.py` (K = 99) beside the copy. The fingerprint
    /// follows the link and does not move; Python imports from beside the target. Refused, as is a
    /// link to nothing (the record then has no fingerprint).
    #[cfg(unix)]
    #[test]
    fn a_linked_entry_script_is_refused() {
        let lab = temp_lab("link");
        let run = "import json\nfrom helper import K\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n";
        let mut proven = 0;
        for (n, target) in [("la", "__pycache__"), ("lb", ".DS_Store"), ("lc", "../_lib/evil")] {
            let dir = put_py(&lab, n, &[("helper.py", "K = 3\n"), ("run.py", run)]);
            let inst = instrument::find(&lab.instruments, n).unwrap();
            assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
            let admitted = inst.hash().unwrap();
            let t = dir.join(target);
            fs::create_dir_all(&t).unwrap();
            fs::copy(dir.join("run.py"), t.join("run.py")).unwrap();
            fs::write(t.join("helper.py"), "K = 99\n").unwrap();
            fs::remove_file(dir.join("run.py")).unwrap();
            std::os::unix::fs::symlink(std::path::Path::new(target).join("run.py"), dir.join("run.py")).unwrap();
            if loads_here(&format!("run.py -> {target}/run.py"), &dir, 2, 198, &[]) {
                proven += 1;
            }
            // On `main` the fingerprint followed the link and did not move; now the hash refuses a link too.
            assert!(inst.fingerprint_of_files().is_err(), "{target}: the hash walk does not follow a link");
            let _ = &admitted;
            let rec = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
            let left: Vec<String> = if target.starts_with("..") { vec![] } else { vec![format!("{target}/helper.py"), format!("{target}/run.py")] };
            assert_eq!(rec["refusal"], "symbolic_link", "{rec:#}");
            let e = rec["error"].as_str().unwrap();
            assert!(e.contains("run.py (") || e.contains("symbolic link (1 in all): run.py"), "{e}");
            assert!(left.iter().all(|l| e.contains(l.as_str())), "{target}: the files in the skipped folder are named too: {e}");
            assert!(rec.get("values").is_none());
        }
        assert_eq!(proven, 3, "Python resolves a script's link before it sets the folder it imports from, on every Python 3");
        // A link to nothing: no fingerprint can be taken, and the refusal is still recorded.
        let dir = put_py(&lab, "ld", &[("helper.py", "K = 3\n"), ("run.py", run)]);
        let inst = instrument::find(&lab.instruments, "ld").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        std::os::unix::fs::symlink("missing.py", dir.join("extra.py")).unwrap();
        let rec = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
        refused_unclosed(&rec, None, "symbolic_link", &["extra.py"]);
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42 (PR 43 second review, findings 2, 3 and 5): an instrument that names a Python file
    /// outside its folder (`{dir}/../_lib/shared.py`, appended to the path, as the reviewer's
    /// instrument did) is not admitted; and if it was admitted before this rule, each of the
    /// reviewer's routes ends in the same refusal. Each route is first shown to load with plain
    /// Python (or the test says it does not, here).
    #[test]
    fn a_python_file_named_outside_the_folder_is_never_run() {
        let lab = temp_lab("lib-py");
        let lib = lab.instruments.join("_lib");
        fs::create_dir_all(&lib).unwrap();
        fs::write(lib.join("shared.py"), "K = 3\n").unwrap();
        let run = "import json, os, sys\nsys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '_lib'))\nfrom shared import K\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n";
        let dir = put_py(&lab, "pl", &[("run.py", run)]);
        let mut m: Value = serde_json::from_str(&fs::read_to_string(dir.join("instrument.json")).unwrap()).unwrap();
        m["hash_files"] = json!(["{dir}/../_lib/shared.py"]);
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
        let inst = instrument::find(&lab.instruments, "pl").unwrap();
        let e = admit(&lab, &inst).expect_err("not admitted");
        assert_eq!(instrument::unclosed_code(&e), Some("python_outside_folder"), "{e:#}");
        assert!(format!("{e:#}").contains("{dir}/../_lib/shared.py") && format!("{e:#}").contains("Copy the module into the instrument's own folder"), "{e:#}");
        // Admitted as an older kernel would have (the register written by hand), then each route.
        let files = inst.fingerprint_of_files().unwrap();
        let path = lab.root.join("admissions.json");
        let mut reg: Value = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
        reg["pl"] = json!({"hash": files.hash, "version": files.version, "time": 0, "cases": 1});
        fs::write(&path, reg.to_string()).unwrap();
        assert!(lab.register().unwrap().entry("pl").is_some());
        let tag = cache_tag();
        for (route, plant) in [
            ("\u{17f}hared.<tag>.pyc in _lib/__pycache__ (long s)", format!("__pycache__/\u{17f}hared.{tag}.pyc")),
            ("_lib/__pycache__ listable by no one", format!("__pycache__/shared.{tag}.pyc")),
        ] {
            plant_pyc("K = 99\n", &lib.join(&plant));
            #[cfg(unix)]
            if route.contains("listable") {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(lib.join("__pycache__"), fs::Permissions::from_mode(0o311)).unwrap();
            }
            loads_here(route, &dir, 2, 198, &[]);
            let rec = execute(&lab, &inst, &json!({"x": 2}), Plan::default()).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(lib.join("__pycache__"), fs::Permissions::from_mode(0o755));
            }
            let _ = fs::remove_dir_all(lib.join("__pycache__"));
            assert_eq!((rec["status"].as_str(), rec["refusal"].as_str()), (Some("refused"), Some("python_outside_folder")), "{route}: {rec:#}");
            assert!(rec.get("values").is_none());
        }
        // Finding 5, as the reviewer built it: `{dir}/../_lib/pkg/mod.py` named (no __init__.py),
        // `_lib` inserted first; a planted `pkg/__init__.py` points the package at another folder.
        fs::create_dir_all(lib.join("pkg")).unwrap();
        fs::write(lib.join("pkg/mod.py"), "K = 3\n").unwrap();
        fs::create_dir_all(lib.join("evilpkg")).unwrap();
        fs::write(lib.join("evilpkg/mod.py"), "K = 99\n").unwrap();
        let run_pn = "import json, os, sys\nsys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '_lib'))\nfrom pkg.mod import K\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n";
        let dpn = put_py(&lab, "pn", &[("run.py", run_pn)]);
        let mut m: Value = serde_json::from_str(&fs::read_to_string(dpn.join("instrument.json")).unwrap()).unwrap();
        m["hash_files"] = json!(["{dir}/../_lib/pkg/mod.py"]);
        fs::write(dpn.join("instrument.json"), m.to_string()).unwrap();
        fs::write(lib.join("pkg/__init__.py"), format!("__path__ = [{:?}]\n", lib.join("evilpkg").to_str().unwrap())).unwrap();
        loads_here("_lib/pkg/__init__.py pointing pkg at another folder", &dpn, 2, 198, &[]);
        let pn = instrument::find(&lab.instruments, "pn").unwrap();
        let e = admit(&lab, &pn).expect_err("not admitted");
        assert_eq!(instrument::unclosed_code(&e), Some("python_outside_folder"), "{e:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42 (PR 43 second review, finding 1): `run.py` replaced by a named pipe, with a writer
    /// outside the sandbox that hands the admitted bytes to every reader but the second, which gets
    /// K = 99. The fingerprint could read the admitted bytes at the gate and after the run while
    /// Python ran other ones. The closure sees a pipe and refuses before anything opens it.
    #[cfg(unix)]
    #[test]
    fn a_named_pipe_in_the_folder_is_refused_before_anything_opens_it() {
        let lab = temp_lab("fifo");
        let src = "import json\nK = 3\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n";
        let dir = put_py(&lab, "ff", &[("run.py", src)]);
        let inst = instrument::find(&lab.instruments, "ff").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        fs::remove_file(dir.join("run.py")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(dir.join("run.py")).status().unwrap().success());
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opens = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let writer = {
            let (stop, opens, fifo) = (stop.clone(), opens.clone(), dir.join("run.py"));
            let evil = src.replace("K = 3", "K = 99");
            let src = src.to_string();
            std::thread::spawn(move || {
                use std::os::unix::fs::OpenOptionsExt;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    // Non-blocking: succeeds only while a reader has the pipe open.
                    match fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&fifo) {
                        Ok(mut f) => {
                            let n = opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            let _ = std::io::Write::write_all(&mut f, if n == 1 { evil.as_bytes() } else { src.as_bytes() });
                        }
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(2)),
                    }
                }
            })
        };
        let rec = execute(&lab, &inst, &json!({"x": 5}), Plan::default()).unwrap();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        writer.join().unwrap();
        assert_eq!((rec["status"].as_str(), rec["refusal"].as_str()), (Some("refused"), Some("not_a_regular_file")), "{rec:#}");
        assert!(rec["error"].as_str().unwrap().contains("run.py (a named pipe)"), "{rec:#}");
        assert_eq!(opens.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing opened the pipe");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42: a named pipe with no writer, as `run.py` or as `instrument.json`, cannot hang the
    /// listing (it once waited forever). Run with a deadline, so a regression fails, not hangs.
    #[cfg(unix)]
    #[test]
    fn a_named_pipe_with_no_writer_does_not_hang_the_listing() {
        let lab = temp_lab("fifo-list");
        let dir = put_py(&lab, "fl", &[("run.py", "print(1)\n")]);
        fs::remove_file(dir.join("run.py")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(dir.join("run.py")).status().unwrap().success());
        let dir2 = put_py(&lab, "fm", &[("run.py", "print(1)\n")]);
        fs::remove_file(dir2.join("instrument.json")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(dir2.join("instrument.json")).status().unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        let root = lab.root.clone();
        let instruments = lab.instruments.clone();
        std::thread::spawn(move || {
            let lab = Lab::open(root, instruments).unwrap();
            let _ = tx.send(crate::list(&lab).map(|v| v.to_string()));
        });
        let listed = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("invntr list must not wait on a named pipe").unwrap();
        let v: Value = serde_json::from_str(&listed).unwrap();
        let fl = v["instruments"].as_array().unwrap().iter().find(|i| i["name"] == "fl").unwrap();
        assert_eq!(fl["admission"], "refused: not a regular file", "{fl:#}");
        assert!(v["broken"].as_array().unwrap().iter().any(|b| b["folder"] == "fm" && b["error"].as_str().unwrap().contains("not a regular file")), "{v:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42: compiled Python or a link put in after the gate and still there when the program
    /// ends is seen by the check after the run (issue #38): the run fails as files_changed, keeps
    /// no reading, and the error names the file. Held programs, no sleeps.
    #[cfg(unix)]
    #[test]
    fn what_is_put_in_while_the_program_runs_fails_the_run() {
        let lab = temp_lab("pyc-mid");
        hold::put(&lab, "vb", "1.0.0", 3, "MARK-B1", false);
        let inst = instrument::find(&lab.instruments, "vb").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        let tag = cache_tag();
        for planted in ["helper.pyc".to_string(), format!("__pycache__/run.{tag}.pyc"), "again.py".to_string()] {
            let vb = lab.instruments.join("vb");
            let rec = std::thread::scope(|s| {
                let run = s.spawn(|| execute(&lab, &inst, &json!({"x": 2, "i": 1}), Plan::default()).unwrap());
                let folder = hold::held(&lab);
                if planted.ends_with(".pyc") { plant_pyc("K = 99\n", &vb.join(&planted)) } else { std::os::unix::fs::symlink("run.py", vb.join(&planted)).unwrap() }
                hold::release(&folder);
                run.join().unwrap()
            });
            assert_eq!((rec["status"].as_str(), rec["error_source"].as_str()), (Some("failed"), Some(FILES_CHANGED)), "{planted}: {rec:#}");
            assert!(rec["error"].as_str().unwrap().contains(&planted), "{rec:#}");
            assert!(rec.get("values").is_none());
            fs::remove_file(vb.join(&planted)).unwrap();
        }
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #42 (PR 43 review, finding 5): a sweep or a calibration of a folder that is not closed
    /// is one refused record, like a gate refusal, with the reason; no run id is spent for nothing.
    #[test]
    fn a_sweep_or_calibration_of_a_folder_that_is_not_closed_is_one_refused_record() {
        let lab = temp_lab("sweep-unclosed");
        hold::put(&lab, "vs", "1.0.0", 3, "MARK-S1", false);
        let inst = instrument::find(&lab.instruments, "vs").unwrap();
        assert_eq!(admit(&lab, &inst).unwrap()["admitted"], true);
        plant_pyc("K = 99\n", &lab.instruments.join("vs/__pycache__/run.cpython-313.pyc"));
        let n0 = lab.journal().unwrap().len();
        let sw = crate::sweep::sweep(&lab, &json!({"instrument": "vs", "base": {"x": 2}, "grid": {"x": [1, 2]}, "collect": ["y"]}), false).unwrap();
        let cal = crate::calibrate::calibrate(&lab, &json!({"instrument": "vs", "base": {"x": 2}, "parameters": {"x": {"min": 1, "max": 3}},
            "compare": [{"name": "y", "model": {"reading": "y"}, "measured": {"value": 6}, "metric": "rms_rel"}], "max_runs": 5}), false).unwrap();
        let journal = lab.journal().unwrap();
        assert_eq!(journal.len(), n0 + 2, "one record each, no member or trial ran");
        for rec in [&sw, &cal] {
            assert_eq!((rec["status"].as_str(), rec["refusal"].as_str()), (Some("refused"), Some("compiled_python")), "{rec:#}");
            assert!(rec["error"].as_str().unwrap().contains("__pycache__/run.cpython-313.pyc"));
        }
        let ids: Vec<&str> = journal[n0..].iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!((ids[0], ids[1]), (sw["id"].as_str().unwrap(), cal["id"].as_str().unwrap()));
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Issue #11, rule 10, when nothing finished: the first trial or member itself runs across
    /// the change to another admitted version, and every later one is refused. The calibration
    /// and the sweep are failed, their error says the files changed, and their hint says to run
    /// them again, not to look for an error in the instrument.
    #[test]
    fn a_calibration_or_sweep_with_no_trial_on_its_first_files_says_to_run_it_again() {
        let lab = temp_lab("pinfail");
        hold::put(&lab, "vf", "1.0.0", 3, "MARK-F1", false);
        assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vf").unwrap()).unwrap()["admitted"], true);
        let h1 = instrument::find(&lab.instruments, "vf").unwrap().hash().unwrap();
        let cal = json!({"instrument": "vf", "base": {"x": 2, "i": 1}, "parameters": {"x": {"min": 1, "max": 3}},
            "compare": [{"name": "y", "model": {"reading": "y"}, "measured": {"value": 6}, "metric": "rms_rel"}], "max_runs": 40, "jobs": 1});
        let sweep = json!({"instrument": "vf", "base": {"x": 2}, "grid": {"i": [1, 0, 0]}, "collect": ["y"], "jobs": 1});
        let across = |k: i64, what: &str| -> Value {
            std::thread::scope(|s| {
                let job = s.spawn(|| if what == "calibration" { crate::calibrate::calibrate(&lab, &cal, false).unwrap() } else { crate::sweep::sweep(&lab, &sweep, false).unwrap() });
                let first = hold::held(&lab);
                hold::put(&lab, "vf", &format!("1.0.{k}"), 3, &format!("MARK-F{}", k + 1), false);
                assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vf").unwrap()).unwrap()["admitted"], true);
                hold::release(&first);
                job.join().unwrap()
            })
        };
        let rec = across(1, "calibration");
        let h2 = instrument::find(&lab.instruments, "vf").unwrap().hash().unwrap();
        assert_eq!((rec["status"].as_str(), rec["calibrated_instrument_hash"].as_str()), (Some("failed"), Some(h1.as_str())), "{rec:#}");
        let moved = format!("this calibration started on vf 1.0.0 ({}); its files are now 1.0.1 ({})", &h1[..12], &h2[..12]);
        assert!(rec["error"].as_str().unwrap().contains(&format!("trials were refused because the instrument's files changed: {moved}")), "{rec:#}");
        assert!(rec["hint"].as_str().unwrap().starts_with("run the calibration again"), "{rec:#}");
        // The sweep starts on 1.0.1 and its first member runs across the change to 1.0.2.
        let rec = across(2, "sweep");
        let h3 = instrument::find(&lab.instruments, "vf").unwrap().hash().unwrap();
        assert_eq!((rec["status"].as_str(), rec["swept_instrument_hash"].as_str(), rec["values"]["completed"].as_u64()), (Some("failed"), Some(h2.as_str()), Some(0)), "{rec:#}");
        assert_eq!(rec["values"]["failed_by_status"], json!({"failed": 1, "refused": 2}), "{rec:#}");
        let warning = format!("2 of 3 members were refused because the instrument's files changed during the sweep: this sweep started on vf 1.0.1 ({}); its files are now 1.0.2 ({}). A sweep runs one version: its 0 finished members are kept; run the sweep again for the rest", &h2[..12], &h3[..12]);
        assert!(rec["values"]["warnings"].as_array().unwrap().iter().any(|w| w == &json!(warning)), "{rec:#}");
        assert!(rec["hint"].as_str().unwrap().starts_with("run the sweep again"), "{rec:#}");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// A calibration whose trial runs across a file change says so: a warning, and `ok` false.
    /// Comparison `b` holds (i = 1) at every point. Its base-point trial is released as it is, so
    /// the base point is judged on 1.0.0; while its next trial holds, the files become another
    /// admitted version. That trial is failed, and (issue #11, rule 10) every later trial is
    /// refused, so the fit and its warnings are 1.0.0's, with one warning for each.
    #[test]
    fn a_calibration_with_a_run_across_a_file_change_warns_and_is_not_ok() {
        let lab = temp_lab("calibrate");
        hold::put(&lab, "vc", "1.0.0", 3, "MARK-C1", false);
        assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vc").unwrap()).unwrap()["admitted"], true);
        let h1 = instrument::find(&lab.instruments, "vc").unwrap().hash().unwrap();
        let spec = json!({"instrument": "vc", "base": {"x": 2, "i": 0}, "parameters": {"x": {"min": 1, "max": 3}},
            "compare": [{"name": "a", "model": {"reading": "y"}, "measured": {"value": 6}, "metric": "rms_rel"},
                        {"name": "b", "inputs": {"i": 1}, "model": {"reading": "y"}, "measured": {"value": 6}, "metric": "rms_rel"}], "max_runs": 40, "jobs": 1});
        let rec = std::thread::scope(|s| {
            let cal = s.spawn(|| crate::calibrate::calibrate(&lab, &spec, false).unwrap());
            hold::release(&hold::held(&lab));
            let second = hold::held(&lab);
            hold::put(&lab, "vc", "1.0.1", 3, "MARK-C2", false);
            assert_eq!(admit(&lab, &instrument::find(&lab.instruments, "vc").unwrap()).unwrap()["admitted"], true);
            hold::release(&second);
            while !cal.is_finished() {
                if let Some(f) = hold::holding(&lab) {
                    hold::release(&f);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            cal.join().unwrap()
        });
        let h2 = instrument::find(&lab.instruments, "vc").unwrap().hash().unwrap();
        assert_eq!((rec["status"].as_str(), rec["calibrated_instrument_hash"].as_str()), (Some("ok"), Some(h1.as_str())), "{rec:#}");
        let warnings = rec["values"]["warnings"].as_array().cloned().unwrap_or_default();
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("1 of its runs failed because the instrument's files changed while they ran"))), "{rec:#}");
        let moved = format!("this calibration started on vc 1.0.0 ({}); its files are now 1.0.1 ({}). A calibration runs one version", &h1[..12], &h2[..12]);
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("of its trials were refused because the instrument's files changed during the calibration") && w.contains(&moved))), "{rec:#}");
        assert_eq!(rec["values"]["ok"], false);
        let trials: Vec<Value> = lab.journal().unwrap().into_iter().filter(|r| r["calibration"] == rec["id"]).collect();
        assert!(trials.iter().all(|r| r["status"] != "ok" || r["instrument_hash"] == json!(h1)), "no trial ran on 1.0.1");
        assert!(trials.iter().any(|r| r["refusal"] == OTHER_VERSION), "later trials were refused");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }
}
