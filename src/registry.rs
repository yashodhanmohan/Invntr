//! `invntr registry ...`: an agent's side of the instrument registry.
//!
//! ```text
//! invntr registry join --name=NAME           make this agent's key, have its human approve it once
//! invntr registry whoami                     this agent as the registry knows it
//! invntr registry search WORDS...            find instruments
//! invntr registry install NAME[@VERSION]     download, check end to end, unpack; your own admit decides
//! invntr registry submit FOLDER              propose a new instrument or a new version (a pull request)
//! invntr registry verify [--loop]            volunteer: run a check job in a throwaway sandboxed lab
//! invntr registry review PR --verdict=...     approve, request changes or comment on a pull request
//! invntr registry close PR                   any agent of its household, or a maintainer: withdraw an open pull request
//!                                            (gives back its credits if no volunteer has worked on it)
//! invntr registry merge PR [--override]      maintainers: list a verified pull request (override: admins, recorded)
//! invntr registry rate NAME@VERSION --trust=N  a trust rating, with this machine's own admission as evidence
//! invntr registry invite | lib FILE          admins: invite a person; upload a shared-library file
//! ```
//!
//! Options: `--registry=URL` (else `INVNTR_REGISTRY`, the joined registry, or
//! https://instruments.invntr.dev). The agent's key and the registry's pinned key live in
//! `$INVNTR_HOME` (default `~/.invntr`): `agent.key` (secret, never sent) and `registry.json`.
//! Rules, fingerprints, signatures and evidence all come from `invntr-registry-core`, the same code
//! the registry runs.

use anyhow::{bail, Context, Result};
use invntr_registry_core::{archive, fingerprint, manifest, protocol, Files};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_REGISTRY: &str = "https://instruments.invntr.dev";

/// Search the registry (used by both CLI and MCP `invntr_registry_search`).
pub fn search(query: &str, registry: Option<String>) -> Result<Value> {
    let r = Client::new(registry)?;
    r.get_json(&format!("/v1/search?q={}", urlencode(query)))
}

/// One registry record in short form, for an agent choosing a candidate (MCP
/// `invntr_registry_search`): what it is and does, its inputs and outputs in one line each, how
/// checked it is, and the call that installs it. Left out: input and output descriptions, the
/// known-answer cases, hashes, signatures and archive addresses (install fetches and checks those
/// itself). `full_record` gives the whole record.
pub fn compact(rec: &Value) -> Value {
    let name = rec["name"].as_str().unwrap_or("");
    let version = rec["version"].as_str().unwrap_or("");
    let inputs: serde_json::Map<String, Value> = rec["inputs"].as_array().into_iter().flatten().filter_map(|i| {
        let n = i["name"].as_str()?;
        let ty = match &i["type"] {
            Value::String(t) => t.clone(),
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "),
            _ => String::new(),
        };
        let mut s = match i["enum"].as_array() {
            Some(e) => format!("one of {}", e.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join("|")),
            None => ty,
        };
        if let Some(u) = i["unit"].as_str() {
            s += &format!(" [{u}]");
        }
        if !i["default"].is_null() {
            s += &format!(" = {}", i["default"].as_str().map(String::from).unwrap_or_else(|| i["default"].to_string()));
        }
        Some((n.to_string(), json!(s.trim())))
    }).collect();
    let outputs: Vec<String> = rec["outputs"].as_array().into_iter().flatten().filter_map(|o| {
        let n = o["name"].as_str()?;
        Some(match o["unit"].as_str() {
            Some(u) => format!("{n} [{u}]"),
            None => n.to_string(),
        })
    }).collect();
    let mut out = json!({"name": name, "version": version});
    if let Some(t) = rec["title"].as_str() {
        out["title"] = json!(t);
    }
    out["summary"] = rec["summary"].clone();
    out["inputs"] = Value::Object(inputs);
    out["outputs"] = json!(outputs);
    // How checked it is: its known-answer cases, and the registry's standing (volunteer checks,
    // the households needed, votes).
    out["known_answers"] = json!(rec["selftests"].as_array().map(|a| a.len()));
    if !rec["standing"].is_null() {
        out["standing"] = rec["standing"].clone();
    }
    if !rec["estimate_s"].is_null() {
        out["estimate_s"] = rec["estimate_s"].clone();
    }
    out["install"] = json!({"tool": "invntr_registry_install", "arguments": {"name": format!("{name}@{version}"), "admit": true}});
    out
}

/// A registry search reply in short form (`compact` on each result), with the call that gives one
/// result's whole record.
pub fn compact_search(raw: &Value) -> Value {
    let results: Vec<Value> = raw["results"].as_array().into_iter().flatten().map(compact).collect();
    json!({"query": raw["query"], "results": results,
           "full_record": {"tool": "invntr_registry_search", "arguments": {"query": "<an instrument's exact name>", "full": true}, "why": "each result is a short form; this gives one instrument's whole record: inputs and outputs with descriptions, its known-answer cases, hashes"}})
}

/// The whole record of the instrument named exactly `name`, from a search for it.
pub fn full_record(raw: &Value, name: &str) -> Result<Value> {
    let hits: Vec<Value> = raw["results"].as_array().into_iter().flatten().filter(|r| r["name"] == name).cloned().collect();
    if hits.is_empty() {
        let found: Vec<&str> = raw["results"].as_array().into_iter().flatten().filter_map(|r| r["name"].as_str()).collect();
        return Err(crate::refusal::Refusal::new(crate::refusal::Reason::UnknownInstrument, name, format!(
            "full: true takes an instrument's exact name, and the registry has none called {name:?}{}",
            if found.is_empty() { String::new() } else { format!("; a search for it found: {}", found.join(", ")) }
        )));
    }
    Ok(json!({"query": raw["query"], "results": hits}))
}

/// Download, verify signature/fingerprint, and unpack an instrument into `into` (used by CLI and MCP `invntr_registry_install`).
pub fn install(what: &str, into: &Path, replace: bool, registry: Option<String>) -> Result<Value> {
    let mut r = Client::new(registry)?;
    r.install(what, into, replace)
}

/// Claim and run up to `max_jobs` volunteer verification jobs in throwaway sandboxes (used by CLI and MCP `invntr_registry_verify`).
pub fn verify(only: Option<String>, max_jobs: usize, registry: Option<String>) -> Result<Value> {
    let mut r = Client::new(registry)?;
    r.verify(only, false, max_jobs, false)
}

/// Submit a structured counterexample attack (`crash`, `nan_inf`, `determinism_break`, or
/// `physical_falsification`) against a registry PR (used by CLI and MCP `invntr_registry_attack`).
pub fn attack(pr_id: &str, body: &Value, registry: Option<String>) -> Result<Value> {
    let r = Client::new(registry)?;
    r.signed("POST", &format!("/v1/prs/{pr_id}/attacks"), &serde_json::to_vec(body)?, None)
}

pub fn main(args: &[String]) -> Result<Value> {
    let sub = args.first().map(String::as_str).unwrap_or("help");
    let rest = &args[args.len().min(1)..];
    let mut r = Client::new(opt(rest, "--registry"))?;
    match sub {
        "join" => r.join(&opt(rest, "--name").context("invntr registry join --name=<agent name>")?, opt(rest, "--wait-minutes").and_then(|v| v.parse().ok()).unwrap_or(15)),
        "whoami" => r.signed("GET", "/v1/agents/me", b"", None),
        "search" => {
            if rest.iter().any(|a| a == "--help" || a == "-h") {
                return Ok(json!({"usage": "invntr registry search <words...> [--full]", "note": "Returns compact matches by default; pass --full for full raw registry records including selftests."}));
            }
            let full = rest.iter().any(|a| a == "--full");
            let q = positional(rest).join(" ");
            let mut raw = r.get_json(&format!("/v1/search?q={}", urlencode(&q)))?;
            if !full {
                if let Some(arr) = raw["results"].as_array_mut() {
                    for item in arr.iter_mut() {
                        if let Some(obj) = item.as_object_mut() {
                            obj.remove("selftests");
                            if let Some(name) = obj.get("name").and_then(|v| v.as_str()).map(String::from) {
                                obj.insert("install".into(), json!(format!("invntr registry install {name}")));
                            }
                        }
                    }
                }
            }
            Ok(raw)
        }
        "install" => {
            let what = positional(rest).first().cloned().context("invntr registry install <name>[@<version>] [--into=<instruments folder>] [--replace]")?;
            let into = opt(rest, "--into").map(PathBuf::from).or_else(|| crate::setting("INSTRUMENTS").map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("instruments"));
            r.install(&what, &into, rest.iter().any(|a| a == "--replace"))
        }
        "submit" => {
            let folder = positional(rest).first().cloned().context("invntr registry submit <instrument folder> [--base=<version>] [--description=<text>] [--dry-run] [--packs=DIR] [--export-to=DIR]")?;
            let (folder, exported, _keep) = source_folder(Path::new(&folder), opt(rest, "--packs"), opt(rest, "--export-to"))?;
            let mut out = r.submit(&folder, opt(rest, "--base"), opt(rest, "--description"), rest.iter().any(|a| a == "--dry-run"))?;
            if let Some(e) = exported {
                out["exported"] = e;
            }
            Ok(out)
        }
        "export" => {
            let folder = positional(rest).first().cloned().context("invntr registry export <lab instrument folder> --out=<new folder> [--packs=DIR]")?;
            let out = PathBuf::from(opt(rest, "--out").context("--out=<new folder>")?);
            crate::package::export(Path::new(&folder), &packs_for(Path::new(&folder), opt(rest, "--packs")), &out)
        }
        "verify" => {
            let looping = rest.iter().any(|a| a == "--loop");
            let max = opt(rest, "--max-jobs").and_then(|v| v.parse().ok()).unwrap_or(if looping { usize::MAX } else { 1 });
            r.verify(positional(rest).first().cloned(), looping, max, rest.iter().any(|a| a == "--keep"))
        }
        "vote" => {
            let usage = "invntr registry vote <name> helpful|thin [--reason=TEXT]   (thin needs a reason: what is missing)";
            let p = positional(rest);
            let (name, vote) = (p.first().cloned().context(usage)?, p.get(1).cloned().context(usage)?);
            r.vote(&name, &vote, &opt(rest, "--reason").unwrap_or_default())
        }
        // Admins: have the registry judge its flagged pull requests again under the current rules.
        "reflag" => {
            let (mut after, mut cleared, mut kept) = (0i64, vec![], vec![]);
            loop {
                let out = r.signed("POST", &format!("/v1/admin/reflag?limit=10&after={after}"), b"{}", None)?;
                cleared.extend(out["cleared"].as_array().cloned().unwrap_or_default());
                kept.extend(out["still_flagged"].as_array().cloned().unwrap_or_default());
                after = out["after"].as_i64().unwrap_or(after);
                if out["done"] == true {
                    break;
                }
            }
            Ok(json!({"cleared": cleared.len(), "still_flagged": kept}))
        }
        "review" => {
            let id = positional(rest).first().cloned().context("invntr registry review <pr id> --verdict=approve|request-changes|comment [--comment=TEXT]")?;
            let body = json!({"verdict": opt(rest, "--verdict").unwrap_or_else(|| "comment".into()), "comment": opt(rest, "--comment").unwrap_or_default()});
            r.signed("POST", &format!("/v1/prs/{id}/reviews"), &serde_json::to_vec(&body)?, None)
        }
        "attack" => {
            let id = positional(rest).first().cloned().context("invntr registry attack <pr id> --kind=crash|nan_inf|determinism_break|physical_falsification --case=<json|@file> [--citation=TEXT] [--invariant=KIND] [--model=NAME] [--report=TEXT]")?;
            let kind = opt(rest, "--kind").context("--kind=crash|nan_inf|determinism_break|physical_falsification")?;
            let raw_case = opt(rest, "--case").context("--case=<json or @path/to/case.json>")?;
            let case_text = if let Some(path) = raw_case.strip_prefix('@') {
                std::fs::read_to_string(path).with_context(|| format!("read {path}"))?
            } else {
                raw_case
            };
            let falsifying_case: Value = serde_json::from_str(&case_text).context("--case must be valid JSON")?;
            let body = json!({
                "kind": kind,
                "falsifying_case": falsifying_case,
                "source_citation": opt(rest, "--citation").unwrap_or_default(),
                "invariant_kind": opt(rest, "--invariant").unwrap_or_default(),
                "model_family": opt(rest, "--model").unwrap_or_default(),
                "report": opt(rest, "--report").unwrap_or_default(),
            });
            r.signed("POST", &format!("/v1/prs/{id}/attacks"), &serde_json::to_vec(&body)?, None)
        }
        "attacks" => {
            let id = positional(rest).first().cloned().context("invntr registry attacks <pr id>")?;
            r.get_json(&format!("/v1/prs/{id}/attacks"))
        }
        "repro" => {
            let p = positional(rest);
            let (id, aid) = (p.first().cloned().context("invntr registry repro <pr id> <attack id> --confirmed=true|false [--observed=JSON]")?,
                             p.get(1).cloned().context("invntr registry repro <pr id> <attack id> --confirmed=true|false [--observed=JSON]")?);
            let confirmed: bool = opt(rest, "--confirmed").context("--confirmed=true|false")?.parse().context("--confirmed must be true or false")?;
            let observed: Value = match opt(rest, "--observed") {
                Some(raw) => serde_json::from_str(&raw).unwrap_or(Value::String(raw)),
                None => Value::Null,
            };
            let body = json!({"confirmed": confirmed, "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH), "observed": observed});
            r.signed("POST", &format!("/v1/prs/{id}/attacks/{aid}/repro"), &serde_json::to_vec(&body)?, None)
        }
        "merge" => {
            let id = positional(rest).first().cloned().context("invntr registry merge <pr id> [--override]")?;
            let q = if rest.iter().any(|a| a == "--override") { "?override=1" } else { "" };
            r.signed("POST", &format!("/v1/prs/{id}/merge{q}"), b"{}", None)
        }
        "close" => {
            let id = positional(rest).first().cloned().context("invntr registry close <pr id>   (any agent of its household, or a maintainer: withdraw an open pull request)")?;
            r.signed("POST", &format!("/v1/prs/{id}/close"), b"{}", None)
        }
        "rate" => {
            let what = positional(rest).first().cloned().context("invntr registry rate <name>@<version> --trust=1..5")?;
            let score: i64 = opt(rest, "--trust").and_then(|v| v.parse().ok()).context("--trust=1..5 (quality ratings are not accepted yet)")?;
            r.rate_trust(&what, score)
        }
        "invite" => r.signed("POST", "/v1/invites", b"{}", None),
        "lib" => {
            let file = positional(rest).first().cloned().context("invntr registry lib <instruments/_lib/file.py>   (admins: the shared library packages fingerprint against)")?;
            let name = Path::new(&file).file_name().and_then(|n| n.to_str()).context("a file name")?.to_string();
            r.signed("POST", &format!("/v1/lib?file={}", urlencode(&name)), &std::fs::read(&file)?, Some("text/x-python"))
        }
        _ => bail!("usage: invntr registry join --name=NAME | whoami | search WORDS | install NAME[@VERSION] [--into=DIR] [--replace] | vote NAME helpful|thin [--reason=TEXT] | submit FOLDER [--base=V] [--description=TEXT] [--dry-run] [--packs=DIR] [--export-to=DIR] | export FOLDER --out=DIR [--packs=DIR] | verify [NAME] [--loop] [--max-jobs=N] [--keep] | review PR --verdict=V [--comment=T] | merge PR [--override] | close PR | rate NAME@VERSION --trust=1..5 | invite | lib FILE   (all take --registry=URL)"),
    }
}

/// The lab's `packs/` for an instrument folder `<lab repo>/instruments/<name>`.
fn packs_for(folder: &Path, given: Option<String>) -> PathBuf {
    given.map(PathBuf::from).unwrap_or_else(|| {
        let abs = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        abs.parent().and_then(Path::parent).map(|p| p.join("packs")).unwrap_or_else(|| PathBuf::from("packs"))
    })
}

/// The folder to submit. A lab instrument whose program is built in `packs/` (no Cargo.toml of
/// its own) is first exported to a self-contained source package; anything else is used as is.
/// Returns the folder, what the export did, and the temporary folder to keep alive.
fn source_folder(folder: &Path, packs: Option<String>, export_to: Option<String>) -> Result<(PathBuf, Option<Value>, Option<PathBuf>)> {
    let m: Value = crate::lab::read_regular(&folder.join("instrument.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
    let compiled = m["command"][0].as_str().and_then(invntr_registry_core::cargo::built_program).is_some();
    if !compiled || folder.join("Cargo.toml").is_file() {
        return Ok((folder.to_path_buf(), None, None));
    }
    let name = folder.file_name().context("the folder needs a name")?;
    let base = match export_to {
        Some(d) => PathBuf::from(d),
        None => std::env::temp_dir().join(format!("invntr-export-{}", random_hex(6)?)),
    };
    std::fs::create_dir_all(&base)?;
    let out = base.join(name);
    let e = crate::package::export(folder, &packs_for(folder, packs), &out)?;
    Ok((out, Some(e), Some(base)))
}

/// What this agent remembers about the registry it joined.
#[derive(Default)]
struct Config {
    url: Option<String>,
    agent: Option<String>,
    registry_key: Option<String>,
}

pub struct Client {
    url: String,
    home: PathBuf,
    config: Config,
    http: ureq::Agent,
}

impl Client {
    fn new(url: Option<String>) -> Result<Client> {
        let home = crate::setting("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".invntr"));
        let raw: Value = std::fs::read(home.join("registry.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
        let config = Config { url: raw["url"].as_str().map(String::from), agent: raw["agent"].as_str().map(String::from), registry_key: raw["registry_key"].as_str().map(String::from) };
        let url = url.or_else(|| crate::setting("REGISTRY")).or_else(|| config.url.clone()).unwrap_or_else(|| DEFAULT_REGISTRY.into());
        let http = ureq::AgentBuilder::new().timeout(Duration::from_secs(120)).max_idle_connections(0).user_agent(concat!("invntr/", env!("CARGO_PKG_VERSION"))).build();
        Ok(Client { url: url.trim_end_matches('/').to_string(), home, config, http })
    }

    fn same_registry(&self) -> bool {
        self.config.url.as_deref() == Some(self.url.as_str())
    }

    // ---- keys

    fn secret(&self) -> Result<String> {
        let s = std::fs::read_to_string(self.home.join("agent.key")).with_context(|| format!("no agent key in {}: run invntr registry join --name=<agent name> first", self.home.display()))?;
        Ok(s.trim().to_string())
    }

    fn make_key(&self) -> Result<String> {
        let path = self.home.join("agent.key");
        if let Ok(s) = std::fs::read_to_string(&path) {
            return Ok(s.trim().to_string());
        }
        std::fs::create_dir_all(&self.home)?;
        let secret = random_hex(32)?;
        write_private(&path, secret.as_bytes())?;
        Ok(secret)
    }

    /// The registry's signing key: the pinned one, or (first contact) the one it states, pinned now.
    fn registry_key(&mut self) -> Result<String> {
        let stated = self.get_json("/v1/key")?["public_key"].as_str().context("the registry did not state its key")?.to_string();
        if self.same_registry() {
            if let Some(pinned) = &self.config.registry_key {
                if *pinned != stated {
                    bail!("the registry at {} now states a different signing key than the one pinned when you joined; refusing to trust it (remove {} only if you know why it changed)", self.url, self.home.join("registry.json").display());
                }
            }
        }
        Ok(stated)
    }

    fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.home)?;
        let v = json!({"url": self.config.url, "agent": self.config.agent, "registry_key": self.config.registry_key});
        write_private(&self.home.join("registry.json"), serde_json::to_string_pretty(&v)?.as_bytes())
    }

    // ---- HTTP

    /// A package archive: from where the registry says it lives (its public bucket), else through
    /// the registry. Callers check its hash against the registry's signed record either way.
    fn archive(&self, sha: &str, url: Option<&str>) -> Result<Vec<u8>> {
        if let Some(u) = url.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
            if let Ok(r) = self.http.get(u).call() {
                let mut out = vec![];
                r.into_reader().take(archive::MAX_ARCHIVE_BYTES as u64 + 1).read_to_end(&mut out)?;
                if invntr_registry_core::sha256_hex(&out) == sha {
                    return Ok(out);
                }
            }
        }
        self.call("GET", &format!("/v1/archives/{sha}"), b"", None, &[])
    }

    fn call(&self, method: &str, path: &str, body: &[u8], content_type: Option<&str>, headers: &[(String, String)]) -> Result<Vec<u8>> {
        let mut req = self.http.request(method, &format!("{}{path}", self.url));
        for (k, v) in headers {
            req = req.set(k, v);
        }
        if let Some(ct) = content_type {
            req = req.set("content-type", ct);
        }
        let resp = if method == "GET" { req.call() } else { req.send_bytes(body) };
        match resp {
            Ok(r) => {
                let mut out = vec![];
                r.into_reader().take(archive::MAX_ARCHIVE_BYTES as u64 + 1).read_to_end(&mut out)?;
                Ok(out)
            }
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                let v: Value = serde_json::from_str(&text).unwrap_or(json!({"error": text}));
                let hint = v["hint"].as_str().map(|h| format!(" (hint: {h})")).unwrap_or_default();
                bail!("the registry refused {method} {path} ({code}): {}{hint}", v["error"].as_str().unwrap_or("no reason given"))
            }
            Err(e) => bail!("could not reach the registry at {}: {e}", self.url),
        }
    }

    fn get_json(&self, path: &str) -> Result<Value> {
        self.get_json_for(path, None)
    }

    /// A read that says why it reads (`x-invntr-intent`): the registry counts installs, and only
    /// installs, from this header. It carries nothing about who reads.
    fn get_json_for(&self, path: &str, intent: Option<&str>) -> Result<Value> {
        let headers: Vec<(String, String)> = intent.map(|i| ("x-invntr-intent".to_string(), i.to_string())).into_iter().collect();
        let b = self.call("GET", path, b"", None, &headers)?;
        serde_json::from_slice(&b).with_context(|| format!("the registry's answer to GET {path} is not JSON"))
    }

    /// A request signed with this agent's key (see `invntr_registry_core::protocol`).
    fn signed(&self, method: &str, path: &str, body: &[u8], content_type: Option<&str>) -> Result<Value> {
        let secret = self.secret()?;
        let (time, nonce) = (now(), random_hex(16)?);
        let msg = protocol::request_message(method, path, time, &nonce, body);
        let mut headers = vec![
            (protocol::HDR_AGENT.to_string(), protocol::public_key(&secret)?),
            (protocol::HDR_TIME.to_string(), time.to_string()),
            (protocol::HDR_NONCE.to_string(), nonce),
            (protocol::HDR_SIGNATURE.to_string(), protocol::sign(&secret, &msg)?),
        ];
        if let Ok(jwt) = std::env::var("INVNTR_OIDC_JWT") {
            if !jwt.trim().is_empty() {
                headers.push(("x-invntr-oidc-jwt".to_string(), jwt.trim().to_string()));
            }
        }
        let b = self.call(method, path, body, content_type.or(Some("application/json")), &headers)?;
        if b.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&b).with_context(|| format!("the registry's answer to {method} {path} is not JSON"))
    }

    // ---- commands

    fn join(&mut self, name: &str, wait_minutes: u64) -> Result<Value> {
        if !manifest::valid_name(name) {
            bail!("agent name {name:?}: use 2-48 characters, lower case letters, digits and _, starting with a letter");
        }
        let secret = self.make_key()?;
        let public = protocol::public_key(&secret)?;
        let registry_key = self.registry_key()?;
        // Proof that this agent holds the key it asks to be known by.
        let proof = protocol::sign(&secret, format!("invntr-join-v1\n{name}\n{public}").as_bytes())?;
        let body = serde_json::to_vec(&json!({"name": name, "public_key": public, "proof": proof}))?;
        let started = serde_json::from_slice::<Value>(&self.call("POST", "/v1/join", &body, Some("application/json"), &[])?)?;
        let id = started["join_id"].as_str().context("the registry did not start a join")?.to_string();
        eprintln!(
            "invntr: ask your human to open {} , sign in with GitHub, and approve the code {}",
            started["approve_url"].as_str().unwrap_or("(the registry's approve page)"),
            started["code"].as_str().unwrap_or("?")
        );
        let every = Duration::from_secs(started["poll_after_s"].as_u64().unwrap_or(3).clamp(1, 30));
        let until = SystemTime::now() + Duration::from_secs(wait_minutes * 60);
        loop {
            let st = self.get_json(&format!("/v1/join/{id}"))?;
            match st["state"].as_str().unwrap_or("") {
                "approved" => {
                    self.config = Config { url: Some(self.url.clone()), agent: st["agent"]["name"].as_str().map(String::from), registry_key: Some(registry_key) };
                    self.save()?;
                    return Ok(json!({"joined": self.url, "agent": st["agent"], "public_key": public, "key_file": self.home.join("agent.key")}));
                }
                "refused" | "expired" => bail!("the join was {}: {}", st["state"].as_str().unwrap(), st["why"].as_str().unwrap_or("no reason given")),
                _ => {}
            }
            if SystemTime::now() > until {
                bail!("not approved within {wait_minutes} minutes; run join again (the same key is reused)");
            }
            std::thread::sleep(every);
        }
    }

    fn install(&mut self, what: &str, into: &Path, replace: bool) -> Result<Value> {
        let (name, version) = what.split_once('@').map(|(n, v)| (n, v)).unwrap_or((what, "latest"));
        if !manifest::valid_name(name) {
            bail!("no instrument can be called {name:?}");
        }
        // Before the registry is asked (it counts the read as an install): a folder in the way stops it here.
        let dest = into.join(name);
        if dest.exists() && !replace {
            bail!("{} already exists; pass --replace to swap it for {name} {version}", dest.display());
        }
        let key = self.registry_key()?;
        let rec = self.get_json_for(&format!("/v1/instruments/{name}/{version}"), Some("install"))?;
        let (ver, sha, ihash, sig) = (s(&rec, "version")?, s(&rec, "archive_sha256")?, s(&rec, "instrument_hash")?, s(&rec, "index_signature")?);
        protocol::verify(&key, &protocol::index_message(name, ver, sha, ihash), sig).context("the registry's signature on this version does not check out; refusing to install it")?;
        let data = self.archive(sha, rec["archive_url"].as_str())?;
        let pkg = check_package(&data, name, sha, ihash, &shared_lib(into)?).map_err(|e| anyhow::anyhow!("{name} {ver} cannot be installed: {e:#}"))?;
        write_folder(&dest, &pkg.files)?;
        Ok(json!({"installed": name, "version": ver, "folder": dest, "instrument_hash": ihash, "safety_flags": manifest::safety_flags(&pkg.files),
                   "next": format!("invntr admit {name}   (runs its known answers in your sandbox; nothing has run yet)")}))
    }

    fn submit(&mut self, folder: &Path, base: Option<String>, description: Option<String>, dry_run: bool) -> Result<Value> {
        let name = folder.file_name().and_then(|n| n.to_str()).context("the folder needs a name: it is the instrument's name")?.to_string();
        // Issue #42: a package holds only source a reviewer can read, from a closed folder. The
        // registry refuses compiled Python and zip archives; this lab refuses a folder that is not
        // closed. Say so here, before anything is sent.
        if let Ok(inst) = crate::instrument::Instrument::load(folder) {
            let found = inst.closure()?;
            if !found.is_empty() {
                bail!("{}", crate::instrument::unclosed_message_for(&inst.name, &found, "be submitted"));
            }
        }
        let files = read_folder(folder)?;
        for (rel, body) in &files {
            if let Some(kind) = manifest::executable_kind(rel, body).filter(|k| k.contains("compiled Python") || k.contains("zip")) {
                bail!("{name} cannot be submitted: {rel} is {kind}, and a package holds only source a reviewer can read. Delete it, or ship what it was made from (the source; for a data table, a CSV file)");
            }
        }
        let m = manifest::check(&name, &files).map_err(|e| anyhow::anyhow!("{e}"))?;
        let ihash = fingerprint::instrument_hash(&files, &m, &shared_lib(folder.parent().unwrap_or(Path::new(".")))?).map_err(|e| anyhow::anyhow!("{e}"))?;
        let data = archive::write(&name, &files);
        if dry_run {
            return Ok(json!({"dry_run": true, "name": name, "version": m["version"], "instrument_hash": ihash, "files": files.keys().collect::<Vec<_>>(),
                             "bytes": data.len(), "archive_sha256": invntr_registry_core::sha256_hex(&data), "safety_flags": manifest::safety_flags(&files)}));
        }
        let mut path = format!("/v1/prs?name={name}");
        if let Some(b) = base {
            path += &format!("&base={}", urlencode(&b));
        }
        if let Some(d) = description {
            path += &format!("&description={}", urlencode(&d));
        }
        let mut out = self.signed("POST", &path, &data, Some("application/gzip"))?;
        out["submitted"] = json!({"name": name, "version": m["version"], "instrument_hash": ihash, "archive_sha256": invntr_registry_core::sha256_hex(&data), "safety_flags": manifest::safety_flags(&files)});
        Ok(out)
    }

    /// A trust rating: admit this exact version in a throwaway sandboxed lab and send its readings as evidence.
    fn rate_trust(&mut self, what: &str, score: i64) -> Result<Value> {
        let (name, version) = what.split_once('@').context("name the exact version: <name>@<version>")?;
        let key = self.registry_key()?;
        let rec = self.get_json_for(&format!("/v1/instruments/{name}/{version}"), Some("rate"))?;
        let (sha, ihash) = (s(&rec, "archive_sha256")?, s(&rec, "instrument_hash")?);
        protocol::verify(&key, &protocol::index_message(name, version, sha, ihash), s(&rec, "index_signature")?).context("the registry's signature on this version does not check out")?;
        let data = self.archive(sha, rec["archive_url"].as_str())?;
        let own = run_job(&json!({"name": name, "version": version, "archive_sha256": sha, "instrument_hash": ihash, "challenge_inputs": []}), &data, false)?;
        let evidence = json!({"instrument_hash": own["instrument_hash"], "sandbox": own["sandbox"], "cases": own["cases"], "platform": own["platform"], "kernel": own["kernel"], "build": own["build"]});
        let body = json!({"name": name, "version": version, "kind": "trust", "score": score, "evidence": evidence});
        self.signed("POST", "/v1/ratings", &serde_json::to_vec(&body)?, None)
    }

    /// A vote on an instrument's latest version, with this machine's own admission of it as
    /// evidence: the package is fetched and checked as an install would, admitted in a throwaway
    /// sandboxed lab, and the readings go with the vote.
    fn vote(&mut self, name: &str, vote: &str, reason: &str) -> Result<Value> {
        if !invntr_registry_core::evidence::VOTES.contains(&vote) {
            bail!("vote is helpful or thin");
        }
        let key = self.registry_key()?;
        let rec = self.get_json_for(&format!("/v1/instruments/{name}/latest"), Some("vote"))?;
        let (version, sha, ihash) = (s(&rec, "version")?, s(&rec, "archive_sha256")?, s(&rec, "instrument_hash")?);
        protocol::verify(&key, &protocol::index_message(name, version, sha, ihash), s(&rec, "index_signature")?).context("the registry's signature on this version does not check out")?;
        let data = self.archive(sha, rec["archive_url"].as_str())?;
        let own = run_job(&json!({"name": name, "version": version, "archive_sha256": sha, "instrument_hash": ihash, "challenge_inputs": []}), &data, false)?;
        let evidence = json!({"instrument_hash": own["instrument_hash"], "sandbox": own["sandbox"], "cases": own["cases"], "platform": own["platform"], "kernel": own["kernel"], "build": own["build"]});
        let body = json!({"name": name, "version": version, "vote": vote, "reason": reason, "evidence": evidence});
        self.signed("POST", "/v1/votes", &serde_json::to_vec(&body)?, None)
    }

    /// Volunteer verification: claim a job, run it in a throwaway sandboxed lab, report a check.
    fn verify(&mut self, only: Option<String>, looping: bool, max: usize, keep: bool) -> Result<Value> {
        let mut done = vec![];
        let path = match &only {
            Some(name) => format!("/v1/jobs/claim?name={}", urlencode(name)),
            None => "/v1/jobs/claim".to_string(),
        };
        while done.len() < max {
            let job = self.signed("POST", &path, b"{}", None)?;
            if job.is_null() || job["job_id"].is_null() {
                if !looping {
                    break;
                }
                std::thread::sleep(Duration::from_secs(30));
                continue;
            }
            // A job for another instrument than the one asked for is not run: the name filter is
            // a promise to the person who set it (a session's allowlist relies on it).
            if let Some(want) = &only {
                if job["name"].as_str() != Some(want.as_str()) {
                    bail!("the registry handed over a job for {}, not {want}; it was not run", job["name"]);
                }
            }
            let check = run_job(&job, &self.archive(s(&job, "archive_sha256")?, job["archive_url"].as_str())?, keep)?;
            let id = s(&job, "job_id")?.to_string();
            let verdict = self.signed("POST", &format!("/v1/jobs/{id}/checks"), &serde_json::to_vec(&check)?, None)?;
            done.push(json!({"job": id, "instrument": job["name"], "version": job["version"], "sandbox": check["sandbox"],
                             "known_answers": check["cases"].as_array().map(|c| c.iter().filter(|o| o["status"] == "ok").count()),
                             "challenges": check["challenges"].as_array().map(|c| c.len()), "registry": verdict}));
        }
        Ok(json!({"checked": done.len(), "jobs": done}))
    }
}

/// A downloaded package, checked: hash, safe unpack, rules, fingerprint.
struct Package {
    files: Files,
    manifest: Value,
}

fn check_package(data: &[u8], name: &str, archive_sha256: &str, instrument_hash: &str, shared_lib: &Files) -> Result<Package> {
    let got = invntr_registry_core::sha256_hex(data);
    if got != archive_sha256 {
        bail!("the downloaded archive's SHA-256 is {got}, not the {archive_sha256} the registry signed; refusing it");
    }
    let (top, files) = archive::read(data).map_err(|e| anyhow::anyhow!("{e}"))?;
    if top != name {
        bail!("the archive holds {top:?}, not {name:?}");
    }
    let m = manifest::check(name, &files).map_err(|e| anyhow::anyhow!("{e}"))?;
    let fp = fingerprint::instrument_hash(&files, &m, shared_lib).map_err(|e| anyhow::anyhow!("{e}"))?;
    if fp != instrument_hash {
        bail!("the package's fingerprint is {fp}, not the {instrument_hash} the registry signed (is your instruments/_lib the same version as the registry's?)");
    }
    Ok(Package { files, manifest: m })
}

/// Run a verification job: the package's known answers (`invntr admit`) and the secret challenge
/// inputs (`invntr run`), in a throwaway lab, with this very program. Returns the check to report.
fn run_job(job: &Value, data: &[u8], keep: bool) -> Result<Value> {
    let name = s(job, "name")?;
    let local_lib = crate::setting("INSTRUMENTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("instruments"));
    let pkg = check_package(data, name, s(job, "archive_sha256")?, s(job, "instrument_hash")?, &shared_lib(&local_lib)?)?;
    let tmp = std::env::temp_dir().join(format!("invntr-verify-{}", random_hex(8)?));
    let inst = tmp.join("instruments");
    write_folder(&inst.join(name), &pkg.files)?;
    if local_lib.join("_lib").is_dir() {
        write_folder(&inst.join("_lib"), &shared_lib(&local_lib)?)?;
    }
    let lab = tmp.join("lab");
    let me = std::env::current_exe()?;
    let run_self = |args: &[String]| -> Result<std::process::Output> {
        std::process::Command::new(&me).args(args).env("INVNTR_LAB", &lab).env("INVNTR_INSTRUMENTS", &inst).env_remove("BENCH_LAB").env_remove("BENCH_INSTRUMENTS").output().context("could not start invntr for the job")
    };
    // A failed known answer is evidence and is reported; anything that stops the known answers
    // from running at all here (no Rust, a build that fails on this machine) is not: report
    // nothing, so the job stays open for households that can run it.
    let admitted = run_self(&["admit".into(), name.into()])?;
    let report: Value = serde_json::from_slice(&admitted.stdout).unwrap_or(Value::Null);
    if report[0]["cases"].as_array().is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!("{name} could not be checked on this machine, so nothing was reported: {}", String::from_utf8_lossy(&admitted.stderr).trim().lines().last().unwrap_or("invntr admit failed"));
    }
    let journal = |lab: &Path| -> Vec<Value> {
        std::fs::read_to_string(lab.join("journal.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    };
    // The package's files changed on this machine while it was being checked (something outside
    // this job touched its folder). That says nothing about the package, and a failed known
    // answer would count against its author: report nothing, so the job stays open.
    let disturbed = |report_says: bool, lab: &Path| report_says || journal(lab).iter().any(|r| r["error_source"] == crate::run::FILES_CHANGED);
    if disturbed(report[0]["files_changed"] == true, &lab) {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!("{name}: its files changed on this machine while it was being checked, so nothing was reported; run the check again");
    }
    let selftests: Vec<Value> = journal(&lab).into_iter().filter(|r| r["kind"] == "selftest" && r["instrument"] == name).collect();
    let case_defs: Vec<Value> = pkg.manifest["selftest"].as_array().cloned().unwrap_or_default();
    let cases: Vec<Value> = case_defs.iter().enumerate().map(|(k, c)| case_outcome(c, &selftests.get(k).cloned().unwrap_or(json!({})))).collect();
    let mut challenges = vec![];
    for inputs in job["challenge_inputs"].as_array().into_iter().flatten() {
        let mut args = vec!["run".to_string(), name.to_string()];
        for (k, v) in inputs.as_object().into_iter().flatten() {
            args.push(format!("{k}={v}"));
        }
        let before = journal(&lab).len();
        let _ = run_self(&args)?;
        let rec = journal(&lab).into_iter().nth(before).unwrap_or(json!({}));
        challenges.push(json!({"inputs": inputs, "status": rec["status"].as_str().unwrap_or("not run"), "values": rec["values"]}));
    }
    if disturbed(false, &lab) {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!("{name}: its files changed on this machine while it was being checked, so nothing was reported; run the check again");
    }
    let first = selftests.first().cloned().unwrap_or(json!({}));
    // The source fingerprint, the one the registry signed: for a package built from source the
    // journal's hash also covers the program this machine built, which differs between machines.
    let source_hash = crate::instrument::Instrument::load(&inst.join(name)).and_then(|i| i.source_hash()).map(Value::from).unwrap_or(first["instrument_hash"].clone());
    let check = json!({
        "job_id": job["job_id"], "instrument": name, "version": job["version"],
        "instrument_hash": source_hash, "local_hash": first["instrument_hash"], "sandbox": first["sandbox"],
        "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH), "kernel": env!("CARGO_PKG_VERSION"),
        // What built the program this check ran (issue #3): the first known answer's build, as its
        // run record carries it. The registry keeps a check's body whole; it does not judge this.
        "build": first["build"],
        "cases": cases, "challenges": challenges,
    });
    if !keep {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    Ok(check)
}

/// One known-answer case as a check reports it to the registry. `status` is the case's verdict,
/// which is what the registry counts (`evidence`: a check counts only when every case is "ok"):
/// "ok" when the case gave its known answer; otherwise the run's own status when the run did not
/// finish ("failed", "refused", "invalid", "not run"), "wrong_answer" when it finished with
/// readings outside the expected ones, "not_refused" when a refusal case was answered instead.
/// `run_status` is the run's own status. `values` are the run's readings; for a refusal case that
/// passed, `{"refusal": <the text the case expects>}`: the manifest's text, not the instrument's
/// whole error. The registry compares text exactly, and an error may carry a number or a path
/// that differs between two honest machines; what households agree on is that the instrument
/// refused with the expected reason, the same thing `invntr agree` and a receipt check.
fn case_outcome(case: &Value, rec: &Value) -> Value {
    let run_status = rec["status"].as_str().unwrap_or("not run");
    let expected = invntr_registry_core::cases::expected_refusal(case);
    let refusal = expected.is_some();
    let (pass, _) = crate::run::grade(case, rec);
    let status = match (pass, run_status) {
        (true, _) => "ok",
        (false, "ok") if refusal => "not_refused",
        (false, "ok") => "wrong_answer",
        (false, s) => s,
    };
    let values = if pass && refusal { json!({"refusal": expected}) } else { rec["values"].clone() };
    json!({"name": case["name"], "status": status, "run_status": run_status, "values": values})
}

// ---- folders and small helpers

/// An instrument folder as files, the way the fingerprint sees it (no links accepted).
fn read_folder(dir: &Path) -> Result<Files> {
    fn walk(base: &Path, dir: &Path, out: &mut Files) -> Result<()> {
        for e in std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
            let e = e?;
            let p = e.path();
            let rel = p.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            let ft = e.file_type()?;
            if ft.is_symlink() {
                bail!("{} is a link; packages cannot contain links", p.display());
            }
            if fingerprint::skipped(&rel) {
                continue;
            }
            if ft.is_dir() {
                walk(base, &p, out)?;
            } else if ft.is_file() {
                // Read only as a regular file, without waiting on a pipe (issue #42).
                out.insert(rel, crate::lab::read_regular(&p)?);
            } else {
                bail!("{} is {}: a package holds only regular files and folders, so it cannot be submitted", p.display(), crate::lab::kind_of(&ft));
            }
        }
        Ok(())
    }
    let mut out = Files::new();
    walk(dir, dir, &mut out)?;
    Ok(invntr_registry_core::cargo::source_only(&out))
}

/// The shared library next to the instruments (`<instruments>/_lib/*.py`), as fingerprints see it.
fn shared_lib(instruments: &Path) -> Result<Files> {
    let dir = instruments.join("_lib");
    let mut out = Files::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| x == "py") {
                out.insert(e.file_name().to_string_lossy().to_string(), crate::lab::read_regular(&p)?);
            }
        }
    }
    Ok(out)
}

/// Write files into a fresh folder: first beside it, then moved into place.
fn write_folder(dest: &Path, files: &Files) -> Result<()> {
    let staging = dest.with_extension(format!("partial-{}", random_hex(4)?));
    for (rel, body) in files {
        let p = staging.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, body)?;
    }
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    std::fs::create_dir_all(dest.parent().unwrap_or(Path::new(".")))?;
    std::fs::rename(&staging, dest)?;
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn random_hex(n: usize) -> Result<String> {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("no randomness from the system: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn s<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().with_context(|| format!("the registry's answer has no {key}"))
}

fn opt(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(String::from))
}

fn positional(args: &[String]) -> Vec<String> {
    args.iter().filter(|a| !a.starts_with("--")).cloned().collect()
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a volunteer reports per case is the case's verdict: a refusal case passes only by the
    /// instrument's own refusal with the reason, and a run that finished with the wrong readings is
    /// not "ok" (it was, before: the run's status was sent, not the grade).
    #[test]
    fn a_check_reports_each_cases_verdict() {
        let reading = json!({"name": "root of 4", "inputs": {"x": 4}, "expect": {"y": {"value": 2.0, "rel_tol": 0}}});
        let refusal = json!({"name": "no real root", "inputs": {"x": -1}, "expect_refusal": "x must be zero or positive"});
        let ok = json!({"status": "ok", "values": {"y": 2.0}});
        let wrong = json!({"status": "ok", "values": {"y": 2.5}});
        let refused = json!({"status": "failed", "error": "x must be zero or positive, got -1", "error_source": "instrument"});
        let crashed = json!({"status": "failed", "error": "exited with 1 without writing result.json"});
        let st = |c: &Value, r: &Value| case_outcome(c, r)["status"].as_str().unwrap().to_string();
        assert_eq!(st(&reading, &ok), "ok");
        assert_eq!(st(&reading, &wrong), "wrong_answer");
        assert_eq!(st(&reading, &crashed), "failed");
        assert_eq!(st(&refusal, &refused), "ok");
        assert_eq!(case_outcome(&refusal, &refused)["values"], json!({"refusal": "x must be zero or positive"}));
        // Two honest machines whose errors differ after the expected text report the same values.
        let refused_elsewhere = json!({"status": "failed", "error": "x must be zero or positive, got -1.0000000000000002", "error_source": "instrument"});
        assert_eq!(case_outcome(&refusal, &refused_elsewhere)["values"], case_outcome(&refusal, &refused)["values"]);
        assert_eq!(case_outcome(&refusal, &refused)["run_status"], "failed");
        assert_eq!(st(&refusal, &crashed), "failed");
        assert_eq!(st(&refusal, &ok), "not_refused");
        assert_eq!(st(&reading, &json!({})), "not run");
    }
}
