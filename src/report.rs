//! `invntr report <study> <folder>`: a report a person reads, generated from a study. Markdown
//! (`report.md`) with each run's files copied beside it as `<run>/<name>`; pictures (PNG) are
//! shown, other files linked. Nothing needs a server. Runs are in the study's order; sweep members
//! fold under their sweep. Stale runs are marked where they are and listed at the top.
//! Reads the lab only: nothing is journalled and nothing under the lab is written.

use crate::instrument;
use crate::lab::Lab;
use crate::present::{self, fmt_num, label_unit, show};
use crate::stale::{self, State, Verdict};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

fn md(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn title_of(r: &Value, manifests: &HashMap<String, Value>) -> String {
    if r["kind"] == "sweep" {
        return format!("Sweep of {}: {}", r["of"].as_str().unwrap_or("?"), sweep_shape(&r["inputs"]));
    }
    let name = r["instrument"].as_str().unwrap_or("");
    manifests.get(name).and_then(|m| m["present"]["title"].as_str()).unwrap_or(name).to_string()
}

/// "grid 3 × 3", "400 random draws", "grid 3 × 2, 10 random draws each".
fn sweep_shape(spec: &Value) -> String {
    let dims: Vec<String> = spec["grid"].as_object().into_iter().flatten().map(|(_, g)| g.as_array().map(Vec::len).or(g["n"].as_u64().map(|n| n as usize)).unwrap_or(0).to_string()).collect();
    let random = spec["random"].as_object().is_some_and(|m| !m.is_empty());
    let count = spec["count"].as_u64().unwrap_or(1);
    match (dims.is_empty(), random) {
        (false, true) => format!("grid {}, {count} random draws each", dims.join(" × ")),
        (false, false) => format!("grid {}", dims.join(" × ")),
        _ => format!("{count} random draws"),
    }
}

fn one_line(r: &Value, manifests: &HashMap<String, Value>) -> String {
    if r["status"] != "ok" {
        return format!("did not finish: {}", r["error"].as_str().unwrap_or(r["status"].as_str().unwrap_or("")));
    }
    if r["kind"] == "sweep" {
        let v = &r["values"];
        let mut s = format!("{} of {} finished", v["completed"], v["members"]);
        if let Some((k, st)) = v["stats"].as_object().and_then(|m| m.iter().next()) {
            if let (Some(a), Some(b)) = (st["p5"].as_f64(), st["p95"].as_f64()) {
                s += &format!("; `{k}` 5-95 % {} to {}", fmt_num(a, 4), fmt_num(b, 4));
            }
        }
        if let Some(f) = v["criterion"]["fraction"].as_f64() {
            s += &format!(", {} % meet the criterion", fmt_num(100.0 * f, 3));
        }
        return s;
    }
    let name = r["instrument"].as_str().unwrap_or("");
    manifests.get(name).map(|m| &m["present"]).filter(|p| p.is_object()).and_then(|p| present::journal_line(p, &r["values"])).unwrap_or_default()
}

fn date(t: f64) -> String {
    let s = crate::rfc3339(t);
    format!("{} {} UTC", &s[..10], &s[11..16])
}

/// Up to 20 plain readings of an instrument without a `present` block.
fn plain_readings(values: &Value) -> Vec<(String, String)> {
    let mut out = vec![];
    for (k, v) in values.as_object().into_iter().flatten() {
        if out.len() >= 20 {
            break;
        }
        match v {
            Value::Number(_) | Value::String(_) | Value::Bool(_) => out.push((k.clone(), show(v, &json!({"digits": 5})))),
            Value::Array(a) if a.len() <= 6 && a.iter().all(|x| !x.is_object() && !x.is_array()) => out.push((k.clone(), show(v, &json!({"digits": 5})))),
            _ => {}
        }
    }
    out
}

fn histogram(xs: &[f64], width: usize) -> String {
    if xs.len() < 2 {
        return String::new();
    }
    let (lo, hi) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
    if !(hi > lo) {
        return format!("all {} values are {}\n", xs.len(), fmt_num(lo, 5));
    }
    let bins = 12;
    let mut c = vec![0usize; bins];
    for &x in xs {
        c[(((x - lo) / (hi - lo)) * bins as f64).floor().min((bins - 1) as f64) as usize] += 1;
    }
    let top = *c.iter().max().unwrap_or(&1);
    let mut s = String::new();
    for (i, n) in c.iter().enumerate() {
        let a = lo + (hi - lo) * i as f64 / bins as f64;
        let b = lo + (hi - lo) * (i + 1) as f64 / bins as f64;
        let _ = writeln!(s, "{:>10} – {:<10} {:<w$} {n}", fmt_num(a, 4), fmt_num(b, 4), "#".repeat((n * width).div_ceil(top.max(1))), w = width);
    }
    s
}

pub fn write(lab: &Lab, study: &str, folder: &Path) -> Result<Value> {
    let studies = lab.studies()?;
    let Some(st) = studies.iter().find(|s| s["name"] == study) else {
        let names: Vec<String> = studies.iter().filter_map(|s| s["name"].as_str().map(|n| format!("{n:?}"))).collect();
        bail!("no study called {study:?}; the studies are: {}", names.join(", "));
    };
    if folder.canonicalize().ok().zip(lab.root.canonicalize().ok()).is_some_and(|(f, l)| f == l) {
        bail!("write the report outside the lab folder itself");
    }
    let journal = lab.journal()?;
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let verdicts = stale::compute(lab, &journal);
    let (good, _) = instrument::scan(&lab.instruments);
    let manifests: HashMap<String, Value> = good.iter().map(|i| (i.name.clone(), i.manifest.clone())).collect();

    let listed: Vec<String> = st["runs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let in_sweep: HashSet<String> = listed
        .iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .filter(|r| r["kind"] == "sweep")
        .flat_map(|r| r["members"].as_array().cloned().unwrap_or_default())
        .filter_map(|x| x.as_str().map(String::from))
        .collect();
    let runs: Vec<&Value> = listed.iter().filter(|id| !in_sweep.contains(*id)).filter_map(|id| by_id.get(id.as_str()).copied()).collect();
    let missing: Vec<&String> = listed.iter().filter(|id| !by_id.contains_key(id.as_str())).collect();
    std::fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;

    let verdict_of = |id: &str| verdicts.get(id).cloned().unwrap_or(Verdict { state: State::Current, reasons: vec![] });
    let n_stale = runs.iter().filter(|r| verdict_of(r["id"].as_str().unwrap_or("")).state == State::Stale).count();
    let n_unknown = runs.iter().filter(|r| verdict_of(r["id"].as_str().unwrap_or("")).state == State::Unknown).count();

    let mut h = String::new();
    let _ = writeln!(h, "# {}\n", md(study));
    let note = st["note"].as_str().unwrap_or("").trim();
    let _ = writeln!(h, "**The question.** {}\n", if note.is_empty() { "(the study has no note)" } else { note });
    let _ = writeln!(h, "Generated by `invntr report` (kernel {}) on {} from the lab at `{}`: {} runs in the study's order{}. Every number below is a journalled reading; each section names its run.\n",
        env!("CARGO_PKG_VERSION"), date(crate::lab::now()), lab.root.display(), runs.len(), if in_sweep.is_empty() { String::new() } else { format!(", {} sweep members folded under their sweeps", listed.iter().filter(|i| in_sweep.contains(*i)).count()) });
    if n_stale > 0 || n_unknown > 0 {
        let _ = writeln!(h, "> **⚠ {n_stale} stale run{}{}.** A stale run was made by an instrument that has changed since, or was fed by a stale run: its numbers may not be what the instrument gives today. Replay it (`invntr replay <run>`) before relying on it.\n",
            if n_stale == 1 { "" } else { "s" }, if n_unknown > 0 { format!(", {n_unknown} that cannot be checked") } else { String::new() });
    }
    // Value references were resolved away before the kernel kept `refs`; say so when it matters.
    if runs.iter().any(|r| r["status"] == "ok" && r["kind"] != "sweep" && r.get("refs").is_none()) {
        let _ = writeln!(h, "> *Fed by* lists the runs whose readings (`@run:key`) or files (`@run/file`) a run took in. Runs made before the kernel kept `refs` show only their file references: a reading they took from another run was copied in as a plain number, and is not traced here.\n");
    }
    // Units of the references, over the whole study.
    let mut tally: std::collections::BTreeMap<String, usize> = Default::default();
    let mut predate = 0;
    for r in &runs {
        if r.get("units").is_some() {
            for u in r["units"].as_array().into_iter().flatten() {
                *tally.entry(u["status"].as_str().unwrap_or("?").to_string()).or_default() += 1;
            }
        } else if r["refs"].as_array().is_some_and(|a| !a.is_empty()) && r["status"] == "ok" && r["kind"] != "sweep" {
            predate += 1;
        }
    }
    if !tally.is_empty() || predate > 0 {
        let order = [("checked", "checked"), ("converted", "converted"), ("unchecked", "could not be checked"), ("overridden", "passed unchecked on request"), ("refused", "refused")];
        let mut parts: Vec<String> = order.iter().filter_map(|(k, l)| tally.get(*k).map(|n| format!("{n} {l}"))).collect();
        if predate > 0 {
            parts.push(format!("{predate} run{} with references made before the kernel checked units", if predate == 1 { "" } else { "s" }));
        }
        let _ = writeln!(h, "> **Units of the references** (`@run:key` passed between runs): {}. Each run's section shows what was compared.\n", parts.join(", "));
    }
    if !missing.is_empty() {
        let _ = writeln!(h, "> The study lists runs this journal does not have: {}.\n", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    }

    // Contents.
    let _ = writeln!(h, "| # | Run | What | Result | |\n|---|---|---|---|---|");
    for (n, r) in runs.iter().enumerate() {
        let id = r["id"].as_str().unwrap_or("");
        let v = verdict_of(id);
        let mark = match v.state {
            State::Stale => "**⚠ stale**",
            State::Unknown if r["status"] == "ok" => "? unchecked",
            _ => "",
        };
        let _ = writeln!(h, "| {} | [{id}](#{id}) | {} | {} | {mark} |", n + 1, md(&title_of(r, &manifests)), md(&one_line(r, &manifests)));
    }
    h += "\n";

    let mut copied = 0;
    for (n, r) in runs.iter().enumerate() {
        let id = r["id"].as_str().unwrap_or("");
        let _ = writeln!(h, "<a id=\"{id}\"></a>\n\n## {}. {} — {id}\n", n + 1, md(&title_of(r, &manifests)));
        let v = verdict_of(id);
        match v.state {
            State::Stale => {
                let _ = writeln!(h, "> **⚠ STALE.** {}. Do not take these numbers at face value until the run is replayed.\n", v.reasons.join("; "));
            }
            State::Unknown if r["status"] == "ok" => {
                let _ = writeln!(h, "> **? Cannot check whether this run is current:** {}.\n", v.reasons.join("; "));
            }
            _ => {}
        }
        let inst = if r["kind"] == "sweep" { r["of"].as_str().unwrap_or("") } else { r["instrument"].as_str().unwrap_or("") };
        let version = if r["kind"] == "sweep" { r["swept_version"].as_str().unwrap_or("") } else { r["version"].as_str().unwrap_or("") };
        let mut meta = vec![format!("run `{id}`"), format!("{} `{inst}` v{version}", if r["kind"] == "sweep" { "sweep of" } else { "instrument" })];
        meta.push(format!("{} ({})", r["status"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or("")));
        if let Some(t) = r["time"].as_f64() {
            meta.push(date(t));
        }
        if let Some(d) = r["duration_s"].as_f64() {
            meta.push(format!("{} s", fmt_num(d, 3)));
        }
        if let Some(p) = r["parent"].as_str() {
            meta.push(format!("replay of {p}"));
        }
        let _ = writeln!(h, "{}\n", meta.join(" · "));
        let feeders = stale::fed_by(r);
        if !feeders.is_empty() {
            let list: Vec<String> = feeders.iter().map(|f| {
                let t = by_id.get(f.as_str()).map(|x| title_of(x, &manifests)).unwrap_or_else(|| "not in the journal".into());
                let link = if listed.contains(f) { format!("[{f}](#{f})") } else { format!("`{f}`") };
                format!("{link} ({})", md(&t))
            }).collect();
            let _ = writeln!(h, "**Fed by:** {}{}\n", list.join(", "), if r.get("refs").is_none() { " (file references only: this run predates recorded value references)" } else { "" });
        } else if r.get("refs").is_none() && r["status"] == "ok" && r["kind"] != "sweep" {
            let _ = writeln!(h, "**Fed by:** not recorded (this run predates recorded references; no file references)\n");
        }

        units_section(&mut h, r);

        if let Some(e) = r["error"].as_str() {
            let _ = writeln!(h, "**The run did not finish:** {}{}\n", md(e), r["hint"].as_str().map(|x| format!(" *Hint: {}*", md(x))).unwrap_or_default());
        }
        if r["status"] == "ok" {
            if r["kind"] == "sweep" {
                sweep_section(&mut h, r, &verdicts);
            } else {
                run_section(&mut h, r, manifests.get(inst));
            }
        }

        // Files beside the report.
        let mut links = vec![];
        let mut pictures = vec![];
        for (name, hash) in r["files"].as_object().into_iter().flatten() {
            if name.contains("..") || name.starts_with('/') {
                continue;
            }
            let dest = folder.join(id).join(name);
            std::fs::create_dir_all(dest.parent().unwrap())?;
            let src = lab.object(hash.as_str().unwrap_or(""));
            if std::fs::copy(&src, &dest).is_ok() {
                copied += 1;
            }
            let rel = format!("{id}/{name}");
            if name.ends_with(".png") || name.ends_with(".jpg") || name.ends_with(".svg") {
                pictures.push(format!("![{name}]({rel})"));
            } else if name.ends_with(".glb") {
                links.push(format!("[{name}]({rel}) (3D: open in `bench-view`, or any glTF viewer)"));
            } else {
                links.push(format!("[{name}]({rel})"));
            }
        }
        for p in &pictures {
            let _ = writeln!(h, "{p}\n");
        }
        if !links.is_empty() {
            let _ = writeln!(h, "**Files:** {}\n", links.join(" · "));
        }
    }
    let path = folder.join("report.md");
    std::fs::write(&path, &h)?;
    Ok(json!({"report": path, "runs": runs.len(), "files_copied": copied, "stale": n_stale, "unchecked": n_unknown,
        "stale_runs": runs.iter().filter(|r| verdict_of(r["id"].as_str().unwrap_or("")).state == State::Stale).map(|r| r["id"].clone()).collect::<Vec<_>>()}))
}

fn unit_text(side: &Value) -> String {
    match side["unit"].as_str() {
        Some(u) => format!("{u} <sub>{}</sub>", md(side["source"].as_str().unwrap_or(""))),
        None if side.is_object() => "unknown".into(),
        None => "-".into(),
    }
}

/// What the kernel checked about each reference's unit (the record's `units`), or that it could not.
fn units_section(h: &mut String, r: &Value) {
    let Some(list) = r["units"].as_array() else {
        if r["refs"].as_array().is_some_and(|a| !a.is_empty()) && r["status"] == "ok" && r["kind"] != "sweep" {
            let _ = writeln!(h, "**Units of the references:** not checked (this run was made before the kernel checked units)\n");
        }
        return;
    };
    if list.is_empty() {
        return;
    }
    let _ = writeln!(h, "**Units of the references**\n\n| Input | Reference | Reading's unit | Input's unit | Result |\n|---|---|---|---|---|");
    for u in list {
        let why = u["why"].as_str().unwrap_or("");
        let result = match u["status"].as_str().unwrap_or("") {
            "checked" => "✔ checked".to_string(),
            "converted" => format!("⇄ converted x {} (as {}){}", show(&u["factor"], &json!({"digits": 6})), u["as"].as_str().unwrap_or(""), if why.is_empty() { String::new() } else { format!(": {why}") }),
            "unchecked" => match u["counts"].as_object() {
                Some(c) => format!("? {} of {} numbers checked; {why}", c.get("checked").cloned().unwrap_or_default(), c.values().filter_map(Value::as_u64).sum::<u64>()),
                None => format!("? not checked: {why}"),
            },
            "overridden" => format!("! passed unchecked on request: {why}"),
            "refused" => format!("✖ refused: {why}"),
            s => s.to_string(),
        };
        let (from, to) = if u["fields"].is_array() { ("(fields)".to_string(), "(fields)".to_string()) } else { (unit_text(&u["from"]), unit_text(&u["to"])) };
        let _ = writeln!(h, "| `{}` | `{}` | {} | {} | {} |", md(u["input"].as_str().unwrap_or("")), md(u["ref"].as_str().unwrap_or("")), from, to, md(&result));
        if let Some(n) = u["note"].as_str() {
            let _ = writeln!(h, "| | | | | *{}* |", md(n));
        }
    }
    h.push('\n');
}

fn run_section(h: &mut String, r: &Value, manifest: Option<&Value>) {
    let values = &r["values"];
    let present = manifest.map(|m| &m["present"]).filter(|p| p.is_object());
    match present {
        Some(p) => {
            if let Some((ok, head, warnings)) = present::verdict(p, values) {
                let _ = writeln!(h, "**Verdict: {} {}**\n", if ok { "✔" } else { "✖" }, md(&head));
                for w in &warnings {
                    let _ = writeln!(h, "- {}", md(w));
                }
                if !warnings.is_empty() {
                    h.push('\n');
                }
            }
            let keys: Vec<(String, String)> = p["key"].as_array().into_iter().flatten().filter_map(|spec| {
                let x = present::at(values, spec["key"].as_str()?)?;
                let unit = spec["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
                Some((spec["label"].as_str().unwrap_or("").to_string(), format!("{}{unit}", show(x, spec))))
            }).collect();
            if !keys.is_empty() {
                let _ = writeln!(h, "| Key figure | |\n|---|---|");
                for (l, x) in keys {
                    let _ = writeln!(h, "| {} | **{}** |", md(&l), md(&x));
                }
                h.push('\n');
            }
            for t in p["tables"].as_array().into_iter().flatten() {
                let Some(rows) = present::rows(t, values) else { continue };
                let cols: Vec<&Value> = t["columns"].as_array().into_iter().flatten().filter(|c| rows.iter().any(|(_, row)| c["key"].as_str().and_then(|k| row.get(k)).is_some())).collect();
                if rows.is_empty() || cols.is_empty() {
                    continue;
                }
                let _ = writeln!(h, "**{}**\n", md(t["title"].as_str().unwrap_or("")));
                let _ = writeln!(h, "| {} | {} |", md(t["row"].as_str().unwrap_or("")), cols.iter().map(|c| md(&label_unit(c))).collect::<Vec<_>>().join(" | "));
                let _ = writeln!(h, "|---|{}|", cols.iter().map(|_| "---:").collect::<Vec<_>>().join("|"));
                let flag = t["flag"].as_str();
                for (name, row) in &rows {
                    let bad = flag.is_some_and(|f| row.get(f) == Some(&Value::Bool(false)));
                    let cells: Vec<String> = cols.iter().map(|c| md(&show(c["key"].as_str().and_then(|k| row.get(k)).unwrap_or(&Value::Null), c))).collect();
                    let _ = writeln!(h, "| {}{} | {} |", md(name), if bad { " ✖" } else { "" }, cells.join(" | "));
                }
                h.push('\n');
            }
            let levers: Vec<String> = p["levers"].as_array().into_iter().flatten().filter_map(|l| {
                let k = l["key"].as_str()?;
                let x = present::at(&r["inputs"], k)?;
                let unit = l["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
                Some(format!("{} = {}{unit}", l["label"].as_str().unwrap_or(k), show(x, &json!({"digits": 6}))))
            }).collect();
            if !levers.is_empty() {
                let _ = writeln!(h, "**Inputs that matter:** {}\n", md(&levers.join("; ")));
            }
            for n in p["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let _ = writeln!(h, "*{}*\n", md(n));
            }
        }
        None => {
            let rows = plain_readings(values);
            if !rows.is_empty() {
                let _ = writeln!(h, "| Reading | |\n|---|---|");
                for (k, x) in rows {
                    let _ = writeln!(h, "| {} | {} |", md(&k), md(&x));
                }
                h.push('\n');
            }
            for w in values["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let _ = writeln!(h, "- ⚠ {}", md(w));
            }
        }
    }
    let all = serde_json::to_string_pretty(&r["inputs"]).unwrap_or_default();
    let _ = writeln!(h, "<details><summary>Every input</summary>\n\n```json\n{all}\n```\n\n</details>\n");
}

fn sweep_section(h: &mut String, r: &Value, verdicts: &HashMap<String, Verdict>) {
    let v = &r["values"];
    let spec = &r["inputs"];
    let _ = writeln!(h, "**What varied:**\n");
    for (p, g) in spec["grid"].as_object().into_iter().flatten() {
        let _ = writeln!(h, "- `{p}`: grid {}", md(&g.to_string()));
    }
    for (p, d) in spec["random"].as_object().into_iter().flatten() {
        let desc = if let Some(u) = d["uniform"].as_array() {
            format!("uniform between {} and {}", show(&u[0], &json!({"digits": 5})), show(&u[1], &json!({"digits": 5})))
        } else if let Some(n) = d["normal"].as_array() {
            format!("normal, mean {}, standard deviation {}", show(&n[0], &json!({"digits": 5})), show(&n[1], &json!({"digits": 4})))
        } else {
            d.to_string()
        };
        let _ = writeln!(h, "- `{p}`: {desc}");
    }
    let _ = writeln!(h, "\n{} members ({}{}), {} finished, {} did not{}.\n", v["members"], sweep_shape(spec),
        if spec["random"].as_object().is_some_and(|m| !m.is_empty()) { format!(", seed {}", spec["seed"]) } else { String::new() }, v["completed"], v["failed"],
        if v["failed"].as_u64().unwrap_or(0) > 0 { format!(" ({})", v["failed_by_status"].as_object().map(|m| m.iter().map(|(k, x)| format!("{x} {k}")).collect::<Vec<_>>().join(", ")).unwrap_or_default()) } else { String::new() });
    let members: Vec<&str> = r["members"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let stale_members: Vec<&str> = members.iter().copied().filter(|m| verdicts.get(*m).is_some_and(|x| x.state == State::Stale)).collect();
    if !stale_members.is_empty() {
        let _ = writeln!(h, "> ⚠ {} of the members are stale (first: {}).\n", stale_members.len(), stale_members.iter().take(5).copied().collect::<Vec<_>>().join(", "));
    }
    let row = |name: &str, s: &Value| -> String {
        let f = |k: &str| s[k].as_f64().map(|x| fmt_num(x, 5)).unwrap_or("-".into());
        format!("| `{}` | {} | {} | {} | {} | {} | {} | {} | {} |", name, s["count"], f("min"), f("p5"), f("p50"), f("mean"), f("p95"), f("max"), f("sd"))
    };
    let head = "| | n | min | 5 % | median | mean | 95 % | max | sd |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|";
    if let Some(st) = v["stats"].as_object().filter(|m| !m.is_empty()) {
        let _ = writeln!(h, "**Collected readings** (sd with n − 1; percentiles interpolated between order statistics)\n\n{head}");
        for (k, s) in st {
            let _ = writeln!(h, "{}", row(k, s));
        }
        h.push('\n');
    }
    if let Some(st) = v["input_stats"].as_object().filter(|m| !m.is_empty()) {
        let _ = writeln!(h, "**The inputs as drawn**\n\n{head}");
        for (k, s) in st {
            let _ = writeln!(h, "{}", row(k, s));
        }
        h.push('\n');
    }
    if let Some(c) = v["criterion"].as_object() {
        let crit: Vec<String> = c.get("within").and_then(Value::as_array).into_iter().flatten().map(|w| {
            let lo = w["min"].as_f64().map(|x| fmt_num(x, 6));
            let hi = w["max"].as_f64().map(|x| fmt_num(x, 6));
            match (lo, hi) {
                (Some(a), Some(b)) => format!("{a} ≤ `{}` ≤ {b}", w["path"].as_str().unwrap_or("")),
                (Some(a), None) => format!("`{}` ≥ {a}", w["path"].as_str().unwrap_or("")),
                (None, Some(b)) => format!("`{}` ≤ {b}", w["path"].as_str().unwrap_or("")),
                _ => String::new(),
            }
        }).collect();
        let frac = c.get("fraction").and_then(Value::as_f64).map(|f| fmt_num(100.0 * f, 3)).unwrap_or("-".into());
        let ci = c.get("fraction_ci95").and_then(Value::as_array).map(|a| format!("{}–{} %", fmt_num(100.0 * a[0].as_f64().unwrap_or(0.0), 3), fmt_num(100.0 * a[1].as_f64().unwrap_or(1.0), 3))).unwrap_or_default();
        let _ = writeln!(h, "**Criterion** {}: **{frac} %** meet it ({} of {} finished members; 95 % interval {ci}). Of every member, unfinished ones counted as failing: {} %.\n",
            crit.join(" and "), c.get("meeting").cloned().unwrap_or_default(), c.get("judged").cloned().unwrap_or_default(), fmt_num(100.0 * c.get("fraction_of_all").and_then(Value::as_f64).unwrap_or(0.0), 3));
    }
    for w in v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let _ = writeln!(h, "- ⚠ {}", md(w));
    }
    // Histograms of each reading, from the table.
    let table = v["table"].as_object();
    for pat in v["collected"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let xs: Vec<f64> = table.into_iter().flat_map(|t| t.values()).flat_map(|row| match &row[pat] {
            Value::Number(n) => vec![n.as_f64().unwrap_or(f64::NAN)],
            Value::Array(a) => a.iter().filter_map(Value::as_f64).collect(),
            _ => vec![],
        }).filter(|x| x.is_finite()).collect();
        let hist = histogram(&xs, 40);
        if !hist.is_empty() {
            let _ = writeln!(h, "\n`{pat}`, {} values:\n\n```\n{hist}```\n", xs.len());
        }
    }
    // The member table (in member order), folded.
    if let Some(t) = table {
        let mut rows: Vec<(&String, &Value)> = t.iter().collect();
        rows.sort_by_key(|(_, r)| r["n"].as_u64().unwrap_or(0));
        let varied: Vec<&str> = v["varied"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let coll: Vec<&str> = v["collected"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let crit = v["criterion"].is_object();
        let _ = writeln!(h, "<details><summary>Every member ({} runs; also in table.csv)</summary>\n", rows.len());
        let _ = writeln!(h, "| n | run | status | {}{} |", varied.iter().chain(coll.iter()).map(|c| format!("`{c}`")).collect::<Vec<_>>().join(" | "), if crit { " | meets" } else { "" });
        let _ = writeln!(h, "|---:|---|---|{}{}|", varied.iter().chain(coll.iter()).map(|_| "---:").collect::<Vec<_>>().join("|"), if crit { "|---" } else { "" });
        for (rid, row) in rows {
            let cells: Vec<String> = varied.iter().chain(coll.iter()).map(|c| show(&row[*c], &json!({"digits": 5}))).collect();
            let meets = if crit { format!(" | {}", match row["meets"].as_bool() { Some(true) => "yes", Some(false) => "no", None => "-" }) } else { String::new() };
            let _ = writeln!(h, "| {} | {} | {} | {}{meets} |", row["n"], rid, row["status"].as_str().unwrap_or(""), cells.join(" | "));
        }
        let _ = writeln!(h, "\n</details>\n");
    }
    let base = serde_json::to_string_pretty(&spec["base"]).unwrap_or_default();
    let _ = writeln!(h, "<details><summary>Base inputs</summary>\n\n```json\n{base}\n```\n\n</details>\n");
}
