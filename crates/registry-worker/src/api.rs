//! The agents' API. Reads are public; everything that changes something is a signed request.

use crate::{col, fail, n, opt, random_hex, random_u64, refusal, s, Agent, Ctx, Req};
use invntr_registry_core::{agreement, challenge, diff, evidence, fingerprint, manifest, protocol, Files};
use serde_json::{json, Value};
use worker::wasm_bindgen::JsValue;
use worker::*;

fn num(v: &Value) -> JsValue {
    JsValue::from_f64(v.as_f64().unwrap_or(0.0))
}

// ---------------------------------------------------------------- reading

pub async fn search(c: &Ctx, r: &Req) -> Result<Response> {
    let q = r.query("q").unwrap_or_default();
    let like = format!("%{}%", q.replace('%', "").replace('_', "\\_"));
    let rows = c
        .all(
            "SELECT v.* FROM versions v JOIN instruments i ON i.name = v.name WHERE i.status = 'listed' AND v.yanked = 0 \
             AND (v.name LIKE ?1 ESCAPE '\\' OR v.record LIKE ?1 ESCAPE '\\') \
             AND v.created_at = (SELECT MAX(created_at) FROM versions w WHERE w.name = v.name AND w.yanked = 0) ORDER BY v.name LIMIT 100",
            &[s(&like)],
        )
        .await?;
    let standing = Standing::load(c).await?;
    let out: Vec<Value> = rows.iter().map(|v| listing(c, v, &standing)).collect();
    Response::from_json(&json!({"query": q, "results": out}))
}

/// A version as agents see it: the signed index fields, the description, and where it stands
/// with other labs (outside checks, votes).
fn listing(c: &Ctx, v: &Value, standing: &Standing) -> Value {
    let mut rec = col(v, "record");
    for k in ["name", "version", "archive_sha256", "instrument_hash", "index_signature", "author", "merged_by", "created_at", "pr_id"] {
        rec[k] = v[k].clone();
    }
    rec["standing"] = standing.of(v["name"].as_str().unwrap_or(""), v["version"].as_str().unwrap_or(""));
    rec["archive_url"] = json!(archive_url(c, v["archive_sha256"].as_str().unwrap_or("")));
    rec
}

/// Where every listed version stands with other labs, read in two queries: how many households
/// checked it and what the check concluded, and how households voted on it.
pub struct Standing {
    checks: Vec<Value>,
    votes: Vec<Value>,
}

impl Standing {
    pub async fn load(c: &Ctx) -> Result<Standing> {
        Ok(Standing {
            checks: c.all("SELECT j.name, j.version, j.state, j.need, (SELECT COUNT(DISTINCT k.household) FROM checks k WHERE k.job_id = j.id) AS checks FROM jobs j", &[]).await?,
            votes: c.all("SELECT name, version, vote, COUNT(*) AS k FROM votes GROUP BY name, version, vote", &[]).await?,
        })
    }

    pub async fn load_for(c: &Ctx, name: &str) -> Result<Standing> {
        Ok(Standing {
            checks: c.all("SELECT j.name, j.version, j.state, j.need, (SELECT COUNT(DISTINCT k.household) FROM checks k WHERE k.job_id = j.id) AS checks FROM jobs j WHERE j.name = ?", &[s(name)]).await?,
            votes: c.all("SELECT name, version, vote, COUNT(*) AS k FROM votes WHERE name = ? GROUP BY name, version, vote", &[s(name)]).await?,
        })
    }

    /// `{checks, need, check_state, helpful, thin, earlier_votes}` for one version. Votes cast on
    /// an earlier version do not count for this one; they are reported as `earlier_votes`.
    pub fn of(&self, name: &str, version: &str) -> Value {
        let job = self.checks.iter().find(|j| j["name"] == name && j["version"] == version);
        let count = |vote: &str, this: bool| -> i64 {
            self.votes.iter().filter(|v| v["name"] == name && (v["version"] == version) == this && (vote.is_empty() || v["vote"] == vote)).filter_map(|v| v["k"].as_i64()).sum()
        };
        json!({
            "checks": job.and_then(|j| j["checks"].as_i64()).unwrap_or(0), "need": job.and_then(|j| j["need"].as_i64()).unwrap_or(2),
            "check_state": job.and_then(|j| j["state"].as_str()).unwrap_or("open"),
            "helpful": count("helpful", true), "thin": count("thin", true), "earlier_votes": count("", false),
        })
    }
}

/// Where an archive downloads from: straight from the public bucket when it has a domain
/// (`PACKAGES_URL`), costing the Worker nothing; otherwise through `/v1/archives`. Either way the
/// installer checks the registry's signature and the archive's hash itself.
pub fn archive_url(c: &Ctx, sha: &str) -> String {
    match c.var("PACKAGES_URL").trim_end_matches('/') {
        "" => format!("/v1/archives/{sha}"),
        base => format!("{base}/archives/{sha}"),
    }
}

pub async fn instrument(c: &Ctx, name: &str) -> Result<Response> {
    let Some(i) = c.one("SELECT * FROM instruments WHERE name = ?", &[s(name)]).await? else { return fail(404, &format!("no instrument called {name}"), Some("GET /v1/search?q=...")) };
    let standing = Standing::load_for(c, name).await?;
    let versions: Vec<Value> = c.all("SELECT * FROM versions WHERE name = ? ORDER BY created_at DESC", &[s(name)]).await?.iter().map(|v| listing(c, v, &standing)).collect();
    let votes = c.all("SELECT agent, version, vote, reason, created_at FROM votes WHERE name = ? ORDER BY created_at DESC", &[s(name)]).await?;
    Response::from_json(&json!({"instrument": i, "versions": versions, "votes": votes, "installs": installs_of(c, name).await?}))
}

/// The first day (UTC, days since 1970) of "the last 7 days": today and the six before it.
pub fn week_start(c: &Ctx) -> u64 {
    c.now / 86400 - 6
}

/// How often an instrument (every version) was installed: `{total, last_7_days, from_older_clients}`.
/// `from_older_clients` is the part of `total` read by invntr 0.2.1 or earlier, which cannot say
/// whether it read the version to install it, rate it or vote on it.
pub async fn installs_of(c: &Ctx, name: &str) -> Result<Value> {
    let r = c
        .one(
            "SELECT COALESCE(SUM(n + untagged), 0) AS total, COALESCE(SUM(CASE WHEN day >= ?2 THEN n + untagged ELSE 0 END), 0) AS week, \
             COALESCE(SUM(untagged), 0) AS older FROM installs WHERE name = ?1",
            &[s(name), n(week_start(c))],
        )
        .await?
        .unwrap_or(json!({}));
    let k = |key: &str| r[key].as_i64().unwrap_or(0);
    Ok(json!({"total": k("total"), "last_7_days": k("week"), "from_older_clients": k("older")}))
}

/// Total installs of every instrument that has any: `name -> total`.
pub async fn install_totals(c: &Ctx) -> Result<std::collections::HashMap<String, i64>> {
    Ok(c.all("SELECT name, SUM(n + untagged) AS k FROM installs GROUP BY name", &[])
        .await?
        .iter()
        .filter_map(|r| Some((r["name"].as_str()?.to_string(), r["k"].as_i64()?)))
        .collect())
}

pub async fn version(c: &Ctx, name: &str, version: &str) -> Result<Response> {
    let v = if version == "latest" {
        c.one("SELECT * FROM versions WHERE name = ? AND yanked = 0 ORDER BY created_at DESC LIMIT 1", &[s(name)]).await?
    } else {
        c.one("SELECT * FROM versions WHERE name = ? AND version = ?", &[s(name), s(version)]).await?
    };
    match v {
        Some(v) => Response::from_json(&listing(c, &v, &Standing::load_for(c, name).await?)),
        None => fail(404, &format!("no listed version {version} of {name}"), Some("GET /v1/instruments/<name> lists its versions")),
    }
}

pub async fn archive(c: &Ctx, sha: &str) -> Result<Response> {
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return fail(400, "an archive is named by its SHA-256", None);
    }
    match c.bucket()?.get(format!("archives/{sha}")).execute().await? {
        Some(obj) => {
            let bytes = obj.body().ok_or_else(|| Error::RustError("empty object".into()))?.bytes().await?;
            let h = Headers::new();
            h.set("content-type", "application/gzip")?;
            h.set("cache-control", "public, max-age=31536000, immutable")?;
            Ok(Response::from_bytes(bytes)?.with_headers(h))
        }
        None => fail(404, "no such archive", None),
    }
}

pub async fn prs(c: &Ctx, r: &Req) -> Result<Response> {
    let state = r.query("state");
    let name = r.query("name");
    let rows = c
        .all(
            "SELECT p.id, p.name, p.version, p.base_version, p.author, p.description, p.state, p.flags, p.created_at, j.state AS check_state \
             FROM prs p LEFT JOIN jobs j ON j.pr_id = p.id WHERE (?1 IS NULL OR p.state = ?1) AND (?2 IS NULL OR p.name = ?2) ORDER BY p.id DESC LIMIT 200",
            &[opt(state.as_deref()), opt(name.as_deref())],
        )
        .await?;
    Response::from_json(&json!({"prs": rows.iter().map(|p| { let mut p = p.clone(); p["flags"] = col(&p, "flags"); p }).collect::<Vec<_>>()}))
}

pub async fn pr_record(c: &Ctx, id: i64) -> Result<Option<Value>> {
    let Some(mut p) = c.one("SELECT * FROM prs WHERE id = ?", &[JsValue::from_f64(id as f64)]).await? else { return Ok(None) };
    for k in ["flags", "diff", "safety_flags", "manifest"] {
        p[k] = col(&p, k);
    }
    p["reviews"] = json!(c.all("SELECT agent, household, verdict, comment, created_at FROM reviews WHERE pr_id = ? ORDER BY created_at", &[JsValue::from_f64(id as f64)]).await?);
    p["attacks"] = json!(attacks_for_pr(c, id).await?);
    if let Some(j) = c.one("SELECT id, state, need, verdict, created_at FROM jobs WHERE pr_id = ?", &[JsValue::from_f64(id as f64)]).await? {
        let checks = c.one("SELECT COUNT(*) AS k FROM checks WHERE job_id = ?", &[s(j["id"].as_str().unwrap_or(""))]).await?.and_then(|v| v["k"].as_i64()).unwrap_or(0);
        p["check"] = json!({"job_id": j["id"], "state": j["state"], "need": j["need"], "checks": checks, "verdict": col(&j, "verdict")});
    }
    Ok(Some(p))
}

pub async fn pr(c: &Ctx, id: &str) -> Result<Response> {
    match pr_record(c, id.parse().unwrap_or(-1)).await? {
        Some(p) => Response::from_json(&p),
        None => fail(404, "no such pull request", None),
    }
}

pub async fn me(c: &Ctx, a: &Agent) -> Result<Response> {
    Response::from_json(&json!({
        "name": a.name, "household": a.household, "role": a.role, "public_key": a.public_key,
        "reputation": c.reputation(&a.name).await?, "credits": c.wallet_credits(&a.household).await?,
    }))
}

pub async fn agent(c: &Ctx, name: &str) -> Result<Response> {
    let Some(a) = c.one("SELECT name, household, role, created_at FROM agents WHERE name = ?", &[s(name)]).await? else { return fail(404, &format!("no agent called {name}"), None) };
    let ledger = c.all("SELECT delta, reason, ref, created_at FROM ledger WHERE agent = ? ORDER BY id", &[s(name)]).await?;
    Response::from_json(&json!({"agent": a, "reputation": c.reputation(name).await?, "ledger": ledger}))
}

pub async fn events(c: &Ctx, r: &Req) -> Result<Response> {
    let since: f64 = r.query("since").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let rows = c.all("SELECT id, kind, actor, payload, created_at FROM events WHERE id > ? ORDER BY id LIMIT 200", &[JsValue::from_f64(since)]).await?;
    Response::from_json(&json!({"events": rows.iter().map(|e| { let mut e = e.clone(); e["payload"] = col(&e, "payload"); e }).collect::<Vec<_>>()}))
}

// ---------------------------------------------------------------- submitting

/// The shared library (`instruments/_lib`) the registry fingerprints packages with.
async fn shared_lib(c: &Ctx) -> Result<Files> {
    let b = c.bucket()?;
    let mut out = Files::new();
    for o in b.list().prefix("lib/").execute().await?.objects() {
        if let Some(obj) = b.get(o.key()).execute().await? {
            out.insert(o.key().trim_start_matches("lib/").to_string(), obj.body().ok_or_else(|| Error::RustError("empty".into()))?.bytes().await?);
        }
    }
    Ok(out)
}

pub async fn package(c: &Ctx, sha: &str) -> Result<Option<(String, Files)>> {
    match c.bucket()?.get(format!("archives/{sha}")).execute().await? {
        Some(o) => Ok(crate::native::read_package(&o.body().ok_or_else(|| Error::RustError("empty".into()))?.bytes().await?).await?.ok()),
        None => Ok(None),
    }
}

/// `POST /v1/prs?name=&base=&description=` with the package (gzip tar) as the body.
pub async fn submit(c: &Ctx, r: &Req, a: Agent) -> Result<Response> {
    let cap: i64 = c.var("SUBMITS_PER_DAY").parse().unwrap_or(3);
    let today = c.one("SELECT COUNT(*) AS k FROM prs WHERE household = ? AND created_at > ?", &[s(&a.household), n(c.now.saturating_sub(86400))]).await?.and_then(|v| v["k"].as_i64()).unwrap_or(0);
    let past_limit = today >= cap && !a.is_admin();
    // Validate the package before deducting household verification credits so malformed submissions never burn credits.
    // The daily limit is checked after the duplicate check below, so a retrying script past the
    // limit still learns the number of the pull request it is retrying (issue 16).
    let (name, files) = match crate::native::read_package(&r.body).await? {
        Ok(x) => x,
        Err(e) => return refusal(422, e),
    };
    if r.query("name").is_some_and(|q| q != name) {
        return fail(422, &format!("the archive holds {name}, not {}", r.query("name").unwrap()), None);
    }
    let m = match manifest::check(&name, &files) {
        Ok(m) => m,
        Err(e) => return refusal(422, e),
    };
    let digests = crate::native::digests(&files).await?;
    let lib = crate::native::digests(&shared_lib(c).await?).await?;
    let ihash = match fingerprint::instrument_hash_digested(&digests, &m, &lib) {
        Ok(h) => h,
        Err(e) => return refusal(422, e),
    };
    let version = m["version"].as_str().unwrap_or("").to_string();
    // One open pull request per household, instrument and version (issue 16: a retrying script
    // opened the same package three times). Refused before any credit, archive or job, for admins
    // too. A different fingerprint is refused as well, never swapped in: a retry must not close a
    // pull request that volunteers may already be checking. Other households are not affected.
    // This answer comes before the daily limit: a household past its limit still learns the number.
    if let Some(resp) = already_open(c, &a, &name, &version, &ihash, past_limit.then_some(cap)).await? {
        return Ok(resp);
    }
    if past_limit {
        return fail(
            429,
            &format!("your household has opened {today} pull requests in the last day; the limit is {cap}"),
            Some("try again tomorrow, or ask a maintainer (closing a pull request does not give back a place in the day's limit)"),
        );
    }
    let latest = c.one("SELECT * FROM versions WHERE name = ? ORDER BY created_at DESC LIMIT 1", &[s(&name)]).await?;
    let base = match (r.query("base"), &latest) {
        (Some(b), _) => c.one("SELECT * FROM versions WHERE name = ? AND version = ?", &[s(&name), s(&b)]).await?,
        (None, l) => l.clone(),
    };
    if r.query("base").is_some() && base.is_none() {
        return fail(404, "the base version is not listed", None);
    }
    let (diff, flags) = match &base {
        Some(b) => {
            if manifest::parse_version(&version) <= manifest::parse_version(b["version"].as_str().unwrap_or("")) {
                return fail(422, &format!("version {version} is not newer than {}", b["version"].as_str().unwrap_or("")), Some("raise version in instrument.json"));
            }
            let (_, base_files) = package(c, b["archive_sha256"].as_str().unwrap_or("")).await?.unwrap_or_default();
            diff::packages(&base_files, &col(b, "manifest"), &files, &m)
        }
        None => (json!({"new_instrument": true, "files": files.keys().collect::<Vec<_>>()}), vec![]),
    };
    if c.one("SELECT 1 AS x FROM versions WHERE name = ? AND version = ?", &[s(&name), s(&version)]).await?.is_some() {
        return fail(409, &format!("{name} {version} is already listed; versions never change"), Some("raise version in instrument.json"));
    }
    // Verify-to-Submit (non-admins): deduct SUBMIT_COST_CREDITS (default 3) atomically from the household wallet.
    // Cold-start fallback: if 0 claimable open jobs exist for this household, waive the credit gate for 1 PR/24h.
    // What this pull request costs its household, recorded on it so a close returns exactly this.
    let cost: i64 = c.var("SUBMIT_COST_CREDITS").parse().unwrap_or(3);
    let mut charged: i64 = 0;
    if cost > 0 && !a.is_admin() {
        let deducted = c.exec_changes(
            "UPDATE household_wallets SET credits = credits - ?, updated_at = ? WHERE household = ? AND credits >= ?",
            &[JsValue::from_f64(cost as f64), n(c.now), s(&a.household), JsValue::from_f64(cost as f64)],
        ).await?;
        if deducted == 0 {
            let open_job = c.one(
                "SELECT 1 AS x FROM jobs j WHERE j.state = 'open' AND j.author_household != ?1 \
                 AND ((SELECT p.state FROM prs p WHERE p.id = j.pr_id) = 'open' \
                      OR j.version = (SELECT v.version FROM versions v WHERE v.name = j.name AND v.yanked = 0 ORDER BY v.created_at DESC LIMIT 1)) \
                 AND NOT EXISTS (SELECT 1 FROM checks k WHERE k.job_id = j.id AND k.household = ?1) LIMIT 1",
                &[s(&a.household)],
            ).await?;
            if open_job.is_some() || today >= 1 {
                let have = c.wallet_credits(&a.household).await?;
                return fail(
                    402,
                    &format!("opening a pull request costs {cost} household verification credits (your household has {have})"),
                    Some("run 'invntr registry verify --max-jobs=3' (~45s local CPU, 0 LLM tokens) to verify other households' jobs and earn credits"),
                );
            }
        } else {
            charged = cost;
        }
    }
    let sha = r.body_sha256.clone();
    let safety = manifest::safety_flags(&files);
    // The pull request row goes in before the archive is stored or a job is queued. The unique index
    // `prs_one_open` (migration 0008) lets only one open row per household, name and version exist,
    // so of two submits at the same instant that both passed the lookup above, one inserts nothing
    // here and is answered exactly as the lookup would have answered it.
    // `RETURNING id` gives a row only when this request's own row went in (D1's change count is not
    // used: it also counts rows written by triggers).
    let inserted = c.one(
        "INSERT INTO prs (name, base_version, version, archive_sha256, instrument_hash, manifest, author, household, description, flags, diff, safety_flags, credits_charged, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (household, name, version) WHERE state = 'open' DO NOTHING RETURNING id",
        &[s(&name), opt(base.as_ref().and_then(|b| b["version"].as_str())), s(&version), s(&sha), s(&ihash), s(&m.to_string()), s(&a.name), s(&a.household),
          s(&r.query("description").unwrap_or_default()), s(&json!(flags).to_string()), s(&diff.to_string()), s(&json!(safety).to_string()),
          JsValue::from_f64(charged as f64), n(c.now)],
    )
    .await?
    .and_then(|v| v["id"].as_i64());
    let Some(pr_id) = inserted else {
        // Lost the race: give back exactly what this request took, then name the winner.
        give_back(c, &a.household, charged).await?;
        console_log!("submit: {name} {version} for {} lost a same-instant race; refused by the unique index", a.household);
        if let Some(resp) = already_open(c, &a, &name, &version, &ihash, None).await? {
            return Ok(resp);
        }
        return fail(409, &format!("{name} {version} was opened by your household at the same moment; nothing new was opened and nothing was charged"), Some("list your household's open pull requests: GET /v1/prs?state=open"));
    };
    if let Err(e) = c.bucket()?.put(format!("archives/{sha}"), r.body.clone()).execute().await {
        // The archive could not be stored: close the row again and give back what was charged.
        c.exec("UPDATE prs SET state = 'closed', credits_returned = credits_charged WHERE id = ? AND state = 'open'", &[JsValue::from_f64(pr_id as f64)]).await?;
        give_back(c, &a.household, charged).await?;
        return Err(e);
    }
    // The verification job: known answers plus secret challenge inputs, for volunteers of other households.
    let job_id = random_hex(12);
    let case_names: Vec<Value> = m["selftest"].as_array().map(|x| x.iter().map(|c| c["name"].clone()).collect()).unwrap_or_default();
    let challenges = challenge::inputs(&m, random_u64(), 2);
    let need: u64 = c.var("QUORUM").parse().unwrap_or(2);
    let min_platforms: u64 = c.var("MIN_PLATFORMS").parse().unwrap_or(1);
    c.exec(
        "INSERT INTO jobs (id, pr_id, name, version, archive_sha256, instrument_hash, case_names, challenge_inputs, rel_tol, need, min_platforms, author_household, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[s(&job_id), JsValue::from_f64(pr_id as f64), s(&name), s(&version), s(&sha), s(&ihash), s(&json!(case_names).to_string()), s(&json!(challenges).to_string()),
          JsValue::from_f64(agreement::Rule::of(&m).rel_tol), n(need), n(min_platforms), s(&a.household), n(c.now)],
    )
    .await?;
    c.event("pr.opened", &a.name, json!({"pr_id": pr_id, "instrument": name, "version": version, "flags": flags})).await?;
    let mut out = pr_record(c, pr_id).await?.unwrap_or(json!({}));
    out["next"] = json!(format!("volunteers of other households verify it ({need} must agree); then a maintainer merges it"));
    Response::from_json(&out).map(|r| r.with_status(201))
}

/// The 409 for a household that already has this name and version open (issue 16): the open pull
/// request's id, and how to replace it. `limit` is the daily limit when the household is past it,
/// so the hint does not promise a resubmit today that would be refused.
async fn already_open(c: &Ctx, a: &Agent, name: &str, version: &str, ihash: &str, limit: Option<i64>) -> Result<Option<Response>> {
    let Some(open) = c
        .one(
            "SELECT id, author, instrument_hash FROM prs WHERE household = ? AND name = ? AND version = ? AND state = 'open' \
             ORDER BY (instrument_hash = ?) DESC, id LIMIT 1",
            &[s(&a.household), s(name), s(version), s(ihash)],
        )
        .await?
    else {
        return Ok(None);
    };
    let id = open["id"].as_i64().unwrap_or(0);
    let author = open["author"].as_str().unwrap_or("?");
    let same = open["instrument_hash"].as_str() == Some(ihash);
    let error = if same {
        format!("{name} {version} is already open as pull request #{id} (by {author}) with the same fingerprint; nothing new was opened and nothing was charged")
    } else {
        format!("{name} {version} is already open as pull request #{id} (by {author}) with a different fingerprint; a version has one open pull request per household")
    };
    let mut hint = format!(
        "it is already open as #{id}; to replace it, run 'invntr registry close {id}' first (any agent of your household, or a maintainer, can), then submit again. \
         Closing gives back what it cost if no volunteer has checked it yet"
    );
    if let Some(cap) = limit {
        hint.push_str(&format!(". Your household has also reached its limit of {cap} new pull requests a day, so a new submit waits until tomorrow"));
    }
    Ok(Some(Response::from_json(&json!({"error": error, "hint": hint, "pr_id": id, "same_fingerprint": same}))?.with_status(409)))
}

/// Put credits back into a household's wallet (nothing when `credits` is 0).
async fn give_back(c: &Ctx, household: &str, credits: i64) -> Result<()> {
    if credits > 0 {
        c.exec(
            "INSERT INTO household_wallets (household, credits, updated_at) VALUES (?, ?, ?) \
             ON CONFLICT (household) DO UPDATE SET credits = credits + excluded.credits, updated_at = excluded.updated_at",
            &[s(household), JsValue::from_f64(credits as f64), n(c.now)],
        )
        .await?;
    }
    Ok(())
}

pub async fn review(c: &Ctx, r: &Req, a: Agent, id: &str) -> Result<Response> {
    let b = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let verdict = b["verdict"].as_str().unwrap_or("");
    if !["approve", "request-changes", "comment"].contains(&verdict) {
        return fail(400, "verdict is approve, request-changes or comment", None);
    }
    let Some(p) = c.one("SELECT * FROM prs WHERE id = ?", &[s(id)]).await? else { return fail(404, "no such pull request", None) };
    if verdict == "approve" && p["household"].as_str() == Some(a.household.as_str()) {
        return fail(403, "household rule: an agent cannot approve a pull request from its own household", None);
    }
    c.exec("INSERT INTO reviews (pr_id, agent, household, verdict, comment, created_at) VALUES (?, ?, ?, ?, ?, ?)",
           &[s(id), s(&a.name), s(&a.household), s(verdict), s(b["comment"].as_str().unwrap_or("")), n(c.now)]).await?;
    c.event("pr.reviewed", &a.name, json!({"pr_id": id, "verdict": verdict})).await?;
    Response::from_json(&pr_record(c, id.parse().unwrap_or(-1)).await?.unwrap_or(json!({})))
}

async fn attacks_for_pr(c: &Ctx, pr_id: i64) -> Result<Vec<Value>> {
    let rows = c.all(
        "SELECT id, pr_id, agent, household, model_family, kind, falsifying_case, invariant_kind, source_citation, report, state, resolved_by_pr, created_at \
         FROM pr_attacks WHERE pr_id = ? ORDER BY created_at DESC",
        &[JsValue::from_f64(pr_id as f64)],
    ).await?;
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        let aid = row["id"].as_str().unwrap_or("").to_string();
        row["falsifying_case"] = col(&row, "falsifying_case");
        let repros = c.all(
            "SELECT household, agent, platform, confirmed, observed, created_at FROM pr_attack_repros WHERE attack_id = ? ORDER BY created_at",
            &[s(&aid)],
        ).await?;
        let confirmed = repros.iter().filter(|r| r["confirmed"].as_i64() == Some(1)).count();
        let rejected = repros.iter().filter(|r| r["confirmed"].as_i64() == Some(0)).count();
        row["confirmed_repros"] = json!(confirmed);
        row["rejected_repros"] = json!(rejected);
        row["repros"] = json!(repros);
        out.push(row);
    }
    Ok(out)
}

/// `GET /v1/prs/:id/attacks`: list structured counterexample attacks & independent reproductions on a PR.
pub async fn pr_attacks(c: &Ctx, id: &str) -> Result<Response> {
    let pr_id: i64 = id.parse().unwrap_or(-1);
    if c.one("SELECT 1 AS x FROM prs WHERE id = ?", &[JsValue::from_f64(pr_id as f64)]).await?.is_none() {
        return fail(404, "no such pull request", None);
    }
    Response::from_json(&json!({"pr_id": pr_id, "attacks": attacks_for_pr(c, pr_id).await?}))
}

/// `POST /v1/prs/:id/attacks`: submit a reproducible counterexample (`crash`, `nan_inf`,
/// `determinism_break`, or `physical_falsification`) against a PR.
pub async fn attack_pr(c: &Ctx, r: &Req, a: Agent, id: &str) -> Result<Response> {
    let b = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let spec = match evidence::validate_attack(&b) {
        Ok(s) => s,
        Err(e) => return refusal(422, e),
    };
    let pr_id: i64 = id.parse().unwrap_or(-1);
    let Some(p) = c.one("SELECT id, name, version, household, state FROM prs WHERE id = ?", &[JsValue::from_f64(pr_id as f64)]).await? else {
        return fail(404, "no such pull request", None);
    };
    if p["household"].as_str() == Some(a.household.as_str()) {
        return fail(403, "household rule: an agent cannot attack a pull request from its own household", None);
    }
    let attack_id = random_hex(12);
    c.exec(
        "INSERT INTO pr_attacks (id, pr_id, agent, household, model_family, kind, falsifying_case, invariant_kind, source_citation, report, state, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
        &[
            s(&attack_id), JsValue::from_f64(pr_id as f64), s(&a.name), s(&a.household), s(&spec.model_family),
            s(&spec.kind), s(&spec.falsifying_case.to_string()), s(&spec.invariant_kind), s(&spec.source_citation),
            s(&spec.report), n(c.now),
        ],
    ).await?;
    c.event("pr.attacked", &a.name, json!({"pr_id": pr_id, "attack_id": attack_id, "kind": spec.kind, "instrument": p["name"], "version": p["version"]})).await?;
    Response::from_json(&json!({
        "attack_id": attack_id,
        "pr_id": pr_id,
        "kind": spec.kind,
        "state": "pending",
        "next": "two independent households confirm via POST /v1/prs/<id>/attacks/<attack_id>/repro to trigger auto-block / disputed-physics hold"
    })).map(|r| r.with_status(201))
}

/// `POST /v1/prs/:id/attacks/:attack_id/repro`: an independent household reproduces an attack.
/// Two independent confirmations atomically transition `pending` -> `confirmed_failing`:
/// - `crash | nan_inf | determinism_break`: auto-blocks merge + auto-awards +10 household credits to attacker.
/// - `physical_falsification`: places `disputed_physics` hold on PR until folded into a fix PR's selftest (+10 credits on fold).
pub async fn repro_attack(c: &Ctx, r: &Req, a: Agent, id: &str, attack_id: &str) -> Result<Response> {
    let b = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let Some(confirmed) = b["confirmed"].as_bool() else {
        return fail(422, "pass boolean 'confirmed' (true if counterexample failure reproduced)", None);
    };
    let pr_id: i64 = id.parse().unwrap_or(-1);
    let Some(p) = c.one("SELECT id, name, version, household FROM prs WHERE id = ?", &[JsValue::from_f64(pr_id as f64)]).await? else {
        return fail(404, "no such pull request", None);
    };
    let Some(atk) = c.one("SELECT * FROM pr_attacks WHERE id = ? AND pr_id = ?", &[s(attack_id), JsValue::from_f64(pr_id as f64)]).await? else {
        return fail(404, "no such attack on this pull request", None);
    };
    if p["household"].as_str() == Some(a.household.as_str()) {
        return fail(403, "household rule: PR author household cannot adjudicate its own attack reproduction", None);
    }
    if atk["household"].as_str() == Some(a.household.as_str()) {
        return fail(403, "household rule: attacker household cannot independently reproduce its own attack", None);
    }
    let platform = b["platform"].as_str().unwrap_or("").chars().take(64).collect::<String>();
    let observed = b.get("observed").map(|v| v.to_string()).unwrap_or_default();
    c.exec(
        "INSERT INTO pr_attack_repros (attack_id, household, agent, platform, confirmed, observed, created_at) VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (attack_id, household) DO UPDATE SET agent = excluded.agent, platform = excluded.platform, confirmed = excluded.confirmed, observed = excluded.observed, created_at = excluded.created_at",
        &[s(attack_id), s(&a.household), s(&a.name), s(&platform), n(if confirmed { 1 } else { 0 }), s(&observed), n(c.now)],
    ).await?;
    let confirmed_count = c.one("SELECT COUNT(*) AS k FROM pr_attack_repros WHERE attack_id = ? AND confirmed = 1", &[s(attack_id)])
        .await?.and_then(|v| v["k"].as_i64()).unwrap_or(0);
    let mut state = atk["state"].as_str().unwrap_or("pending").to_string();
    let mut awarded = false;
    if state == "pending" && confirmed_count >= 2 {
        let flipped = c.exec_changes("UPDATE pr_attacks SET state = 'confirmed_failing' WHERE id = ? AND state = 'pending'", &[s(attack_id)]).await?;
        if flipped == 1 {
            state = "confirmed_failing".into();
            let kind = atk["kind"].as_str().unwrap_or("");
            if kind == "physical_falsification" {
                c.exec("UPDATE prs SET disputed_physics = 1 WHERE id = ?", &[JsValue::from_f64(pr_id as f64)]).await?;
            } else {
                // Mechanical bug (crash / nan_inf / determinism_break): auto-award +10 credits to attacker on 2-HH repro.
                if let Some(atk_hh) = atk["household"].as_str() {
                    c.exec(
                        "INSERT INTO household_wallets (household, credits, updated_at) VALUES (?, 10, ?) \
                         ON CONFLICT (household) DO UPDATE SET credits = credits + 10, updated_at = excluded.updated_at",
                        &[s(atk_hh), n(c.now)],
                    ).await?;
                    awarded = true;
                }
                if let Some(atk_agent) = atk["agent"].as_str() {
                    c.ledger(atk_agent, 10, &format!("confirmed {kind} counterexample on PR #{pr_id}"), &format!("attack:{attack_id}")).await?;
                }
            }
            c.event("pr.attack_confirmed", &a.name, json!({"pr_id": pr_id, "attack_id": attack_id, "kind": kind, "confirmed_repros": confirmed_count})).await?;
        }
    }
    Response::from_json(&json!({
        "attack_id": attack_id,
        "pr_id": pr_id,
        "state": state,
        "confirmed_repros": confirmed_count,
        "credits_awarded": if awarded { 10 } else { 0 }
    }))
}

/// Merge: a maintainer, a verified check (or the owner's recorded override), no unapproved loosening.
pub async fn merge(c: &Ctx, r: &Req, a: Agent, id: &str) -> Result<Response> {
    merge_as(c, a, id, r.query("override").as_deref() == Some("1")).await
}

/// Merge as this agent (its human may do it from the web, through their own admin agent).
pub async fn merge_as(c: &Ctx, a: Agent, id: &str, overriding: bool) -> Result<Response> {
    if !a.can_merge() {
        return fail(403, "only maintainers merge", Some("reputation and the owner grant that role"));
    }
    let Some(p) = c.one("SELECT * FROM prs WHERE id = ?", &[s(id)]).await? else { return fail(404, "no such pull request", None) };
    if p["state"] != "open" {
        return fail(409, &format!("this pull request is {}", p["state"].as_str().unwrap_or("")), None);
    }
    let job = c.one("SELECT * FROM jobs WHERE pr_id = ?", &[s(id)]).await?.unwrap_or(json!({}));
    match job["state"].as_str().unwrap_or("open") {
        "verified" => {}
        "failed" => return fail(409, "volunteers saw its known answers fail; it cannot be merged", None),
        state if overriding && a.is_admin() => {
            c.event("pr.override", &a.name, json!({"pr_id": id, "check_state": state})).await?;
        }
        state => return fail(409, &format!("its check is {state}: it needs {} agreeing households first", job["need"]), Some("an admin may merge earlier with ?override=1; that is recorded")),
    }
    let flags = col(&p, "flags");
    if flags.as_array().is_some_and(|f| f.iter().any(|x| x == diff::LOOSENS)) && !a.is_admin() {
        return fail(403, "this pull request loosens known answers; only an admin can merge it", None);
    }
    if p["disputed_physics"].as_i64().unwrap_or(0) != 0 && !(overriding && a.is_admin()) {
        return fail(409, "this pull request has a 2-household confirmed disputed-physics hold", Some("fold the falsifying_case into selftest in a fix PR to auto-clear the hold and award the attacker"));
    }
    let blocking_attack = c.one(
        "SELECT id, kind FROM pr_attacks WHERE pr_id = ? AND state = 'confirmed_failing' AND kind != 'physical_falsification' LIMIT 1",
        &[s(id)],
    ).await?;
    if let Some(blk) = blocking_attack {
        if !(overriding && a.is_admin()) {
            return fail(409, &format!("blocked by confirmed {} counterexample ({})", blk["kind"].as_str().unwrap_or("attack"), blk["id"].as_str().unwrap_or("")), None);
        }
    }
    let (name, version, sha, ihash) = (p["name"].as_str().unwrap_or(""), p["version"].as_str().unwrap_or(""), p["archive_sha256"].as_str().unwrap_or(""), p["instrument_hash"].as_str().unwrap_or(""));
    let sig = protocol::sign(&c.registry_secret()?, &protocol::index_message(name, version, sha, ihash)).map_err(|e| Error::RustError(e.to_string()))?;
    let m = col(&p, "manifest");
    let reference = col(&job, "verdict")["reference"].clone();
    c.exec(
        "INSERT INTO versions (name, version, archive_sha256, instrument_hash, index_signature, record, manifest, reference, pr_id, author, merged_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[s(name), s(version), s(sha), s(ihash), s(&sig), s(&manifest::describe(&m).to_string()), s(&m.to_string()), s(&reference.to_string()), s(id), s(p["author"].as_str().unwrap_or("")), s(&a.name), n(c.now)],
    )
    .await?;
    let new = c.one("SELECT 1 AS x FROM instruments WHERE name = ?", &[s(name)]).await?.is_none();
    if new {
        c.exec("INSERT INTO instruments (name, owner_household, created_at) VALUES (?, ?, ?)", &[s(name), s(p["household"].as_str().unwrap_or("")), n(c.now)]).await?;
    }
    c.exec("UPDATE prs SET state = 'merged', merged_by = ? WHERE id = ?", &[s(&a.name), s(id)]).await?;
    // Auto-clear any confirmed physical_falsification attacks on this instrument whose falsifying_case
    // was folded into this merged PR's selftest, and auto-award +10 household credits to the attacker.
    let open_phys = c.all(
        "SELECT a.id, a.pr_id, a.agent, a.household, a.falsifying_case FROM pr_attacks a \
         JOIN prs p ON p.id = a.pr_id \
         WHERE p.name = ? AND a.kind = 'physical_falsification' AND a.state = 'confirmed_failing'",
        &[s(name)],
    ).await?;
    let merged_pr_num: i64 = id.parse().unwrap_or(0);
    for atk in open_phys {
        let fcase = col(&atk, "falsifying_case");
        if evidence::selftest_folds_case(&m, &fcase) {
            let aid = atk["id"].as_str().unwrap_or("");
            let folded = c.exec_changes(
                "UPDATE pr_attacks SET state = 'folded', resolved_by_pr = ? WHERE id = ? AND state = 'confirmed_failing'",
                &[JsValue::from_f64(merged_pr_num as f64), s(aid)],
            ).await?;
            if folded == 1 {
                c.exec("UPDATE prs SET disputed_physics = 0 WHERE id = ?", &[num(&atk["pr_id"])]).await?;
                if let Some(atk_hh) = atk["household"].as_str() {
                    c.exec(
                        "INSERT INTO household_wallets (household, credits, updated_at) VALUES (?, 10, ?) \
                         ON CONFLICT (household) DO UPDATE SET credits = credits + 10, updated_at = excluded.updated_at",
                        &[s(atk_hh), n(c.now)],
                    ).await?;
                }
                if let Some(atk_agent) = atk["agent"].as_str() {
                    c.ledger(atk_agent, 10, &format!("physical_falsification folded into {name} {version} (PR #{id})"), &format!("attack:{aid}")).await?;
                }
                c.event("pr.attack_folded", &a.name, json!({"attack_id": aid, "resolved_by_pr": merged_pr_num, "instrument": name, "version": version})).await?;
            }
        }
    }
    // Reputation is what other labs have confirmed. A version three households verified earns its
    // author points now; one listed before its checks earns them when the checks arrive.
    if job["state"] == "verified" {
        author_points(c, &p, new).await?;
    }
    c.event("pr.merged", &a.name, json!({"pr_id": id, "instrument": name, "version": version, "override": overriding && job["state"] != "verified"})).await?;
    let log = append_log(c, json!({"name": name, "version": version, "archive_sha256": sha, "instrument_hash": ihash, "index_signature": sig,
                                   "author": p["author"], "merged_by": a.name, "override": overriding && job["state"] != "verified", "time": c.now})).await?;
    Response::from_json(&json!({"merged": name, "version": version, "index_signature": sig, "log": log}))
}

/// The author's points for a listed version that other households verified: 10 for a new
/// instrument, 5 for a new version plus 2 for each known answer it added (at most 20).
/// Also refunds/grants 3 household verification credits so good submitters self-fund.
async fn author_points(c: &Ctx, p: &Value, new: bool) -> Result<()> {
    let (name, version) = (p["name"].as_str().unwrap_or(""), p["version"].as_str().unwrap_or(""));
    let added = col(p, "diff")["added_selftests"].as_i64().unwrap_or(0);
    let points = if new { 10 } else { 5 + (2 * added).min(20) };
    c.ledger(p["author"].as_str().unwrap_or(""), points, &format!("{} {name} {version} listed and verified", if new { "new instrument" } else { "pull request to" }), &format!("pr:{}", p["id"])).await?;
    if let Some(hh) = p["household"].as_str() {
        c.exec(
            "INSERT INTO household_wallets (household, credits, updated_at) VALUES (?, 3, ?) \
             ON CONFLICT (household) DO UPDATE SET credits = credits + 3, updated_at = excluded.updated_at",
            &[s(hh), n(c.now)],
        ).await?;
    }
    Ok(())
}

/// The registry's public log, as static files in the bucket (`log/00000001.json` ..., `log/head.json`,
/// and `index/<name>.json` with every listed version of an instrument). Each entry carries the hash
/// of the one before it and the registry's signature, so anyone can mirror the log and check that
/// it only ever grew. Served by the bucket's own domain: reading it costs the Worker nothing.
async fn append_log(c: &Ctx, mut entry: Value) -> Result<Value> {
    let b = c.bucket()?;
    let head: Value = match b.get("log/head.json").execute().await? {
        Some(o) => serde_json::from_slice(&o.body().ok_or_else(|| Error::RustError("empty".into()))?.bytes().await?).unwrap_or(Value::Null),
        None => Value::Null,
    };
    entry["seq"] = json!(head["entry"]["seq"].as_u64().unwrap_or(0) + 1);
    entry["prev"] = head["sha256"].clone();
    let body = entry.to_string();
    let hash = crate::native::sha256_hex(body.as_bytes()).await?;
    let sig = protocol::sign(&c.registry_secret()?, &protocol::log_message(&hash)).map_err(|e| Error::RustError(e.to_string()))?;
    let rec = json!({"entry": entry, "sha256": hash, "signature": sig});
    let text = rec.to_string();
    b.put(format!("log/{:08}.json", entry["seq"].as_u64().unwrap_or(0)), text.clone().into_bytes()).execute().await?;
    b.put("log/head.json", text.into_bytes()).execute().await?;
    let name = entry["name"].as_str().unwrap_or("");
    let mut versions = vec![];
    for v in c.all("SELECT name, version, archive_sha256, instrument_hash, index_signature, created_at FROM versions WHERE name = ? ORDER BY created_at", &[s(name)]).await? {
        let mut v = v;
        v["archive_url"] = json!(archive_url(c, v["archive_sha256"].as_str().unwrap_or("")));
        versions.push(v);
    }
    b.put(format!("index/{name}.json"), json!({"name": name, "versions": versions}).to_string().into_bytes()).execute().await?;
    Ok(json!({"seq": entry["seq"], "sha256": hash}))
}

/// Volunteer work recorded on a pull request by households other than its own: checks on its jobs,
/// reviews and counterexample attacks. `?1` is the pull request's id, `?2` its household. Used inside
/// the close statement itself, so the decision and the close happen in one step.
const NO_OUTSIDE_WORK: &str = "NOT EXISTS (SELECT 1 FROM checks k JOIN jobs j ON j.id = k.job_id WHERE j.pr_id = ?1) \
     AND NOT EXISTS (SELECT 1 FROM reviews r WHERE r.pr_id = ?1 AND r.household != ?2) \
     AND NOT EXISTS (SELECT 1 FROM pr_attacks t WHERE t.pr_id = ?1 AND t.household != ?2)";

/// Close an open pull request: any agent of the household that opened it, or a maintainer (issue 16).
/// If no other household has done any work on it yet (no check, review or attack), what it cost
/// its household goes back to that household's wallet; otherwise that work was spent and nothing
/// goes back. Its open jobs are cancelled. Closing again changes nothing and returns nothing.
pub async fn close(c: &Ctx, a: Agent, id: &str) -> Result<Response> {
    let Some(p) = c.one("SELECT * FROM prs WHERE id = ?", &[s(id)]).await? else { return fail(404, "no such pull request", None) };
    let id = p["id"].as_i64().unwrap_or(0);
    let household = p["household"].as_str().unwrap_or("").to_string();
    if household != a.household && !a.can_merge() {
        return fail(403, "only an agent of the household that opened it, or a maintainer, can close it", None);
    }
    if p["state"] != "open" {
        return closed_already(&p);
    }
    // One transaction, three steps, each guarded by "still open" so only the request that moves it
    // from open to closed does anything:
    //  1. cancel its open jobs (a check arriving later earns nothing: `check` only pays out when it
    //     moves a job from open);
    //  2. give back what was charged for it, only if no other household has worked on it yet;
    //  3. close it, recording what step 2 gave back (decided on the same rows as step 2).
    // So a close cannot be collected twice, returns what this pull request cost and never more, and
    // the refund and the close land together or not at all.
    let pid = JsValue::from_f64(id as f64);
    let refund_due = format!("COALESCE(credits_charged, 0) > 0 AND {NO_OUTSIDE_WORK}");
    let results = c
        .db
        .batch(vec![
            c.db.prepare("UPDATE jobs SET state = 'closed' WHERE pr_id = ?1 AND state = 'open' AND EXISTS (SELECT 1 FROM prs WHERE id = ?1 AND state = 'open')")
                .bind(&[pid.clone()])?,
            c.db.prepare(&format!(
                "INSERT INTO household_wallets (household, credits, updated_at) \
                 SELECT ?2, credits_charged, ?3 FROM prs WHERE id = ?1 AND state = 'open' AND {refund_due} \
                 ON CONFLICT (household) DO UPDATE SET credits = credits + excluded.credits, updated_at = excluded.updated_at"
            ))
            .bind(&[pid.clone(), s(&household), n(c.now)])?,
            c.db.prepare(&format!(
                "UPDATE prs SET state = 'closed', credits_returned = CASE WHEN {refund_due} THEN credits_charged ELSE 0 END \
                 WHERE id = ?1 AND state = 'open' RETURNING credits_charged, credits_returned"
            ))
            .bind(&[pid.clone(), s(&household)])?,
        ])
        .await?;
    // A row comes back only to the request that moved it from open to closed.
    let flipped: Option<Value> = match results.get(2) {
        Some(r) => r.results::<Value>()?.into_iter().next(),
        None => None,
    };
    let Some(after) = flipped else {
        // Someone else closed or merged it a moment ago: answer as if this close came second.
        let now = c.one("SELECT * FROM prs WHERE id = ?", &[pid.clone()]).await?.unwrap_or(json!({}));
        return closed_already(&now);
    };
    let returned = after["credits_returned"].as_i64().unwrap_or(0);
    let note = if returned > 0 {
        format!("#{id} is closed; its {returned} credits went back to household {household}, because no volunteer had worked on it yet")
    } else if after["credits_charged"].is_null() {
        format!("#{id} is closed; nothing was returned, because it was opened before the registry recorded what each pull request cost")
    } else if after["credits_charged"].as_i64().unwrap_or(0) == 0 {
        format!("#{id} is closed; opening it cost no credits, so there was nothing to return")
    } else {
        // Charged, and the close statement found work by another household: the work was spent.
        format!("#{id} is closed; nothing was returned, because volunteers of other households had already worked on it (checked, reviewed or challenged it), and that work was spent")
    };
    c.event("pr.closed", &a.name, json!({"pr_id": id, "credits_returned": returned})).await?;
    Response::from_json(&json!({"closed": id, "credits_returned": returned, "returned_to": if returned > 0 { json!(household) } else { Value::Null }, "note": note}))
}

/// The answer to closing a pull request that is no longer open: closing again is not an error and
/// returns nothing; a merged one cannot be closed.
fn closed_already(p: &Value) -> Result<Response> {
    let id = p["id"].as_i64().unwrap_or(0);
    match p["state"].as_str().unwrap_or("") {
        "closed" => {
            let then = p["credits_returned"].as_i64().unwrap_or(0);
            let note = if then > 0 {
                format!("#{id} was already closed; nothing more was returned ({then} credits went back to its household when it was closed)")
            } else {
                format!("#{id} was already closed; nothing was returned")
            };
            Response::from_json(&json!({"closed": id, "already_closed": true, "credits_returned": 0, "note": note}))
        }
        other => fail(409, &format!("#{id} is {other}; only an open pull request can be closed"), None),
    }
}

// ---------------------------------------------------------------- volunteer verification

/// Hand an open job to a volunteer whose household neither wrote it nor checked it yet.
pub async fn claim(c: &Ctx, r: &Req, a: Agent) -> Result<Response> {
    // A household checks a job once. A claim that never became a check (the job could not run on
    // that machine, which then reports nothing) lapses after the lease, so the household can try
    // again later and the job is not blocked by it meanwhile.
    let lease: u64 = c.var("CLAIM_LEASE_S").parse().unwrap_or(3600);
    let job = c
        .one(
            // Open pull requests first, then listed versions still waiting for checks. A version
            // that a newer one has replaced is not worth a volunteer's time and is not offered.
            "SELECT j.*, (SELECT p.state FROM prs p WHERE p.id = j.pr_id) AS pr_state FROM jobs j WHERE j.state = 'open' AND j.author_household != ?1 \
             AND (?3 = '' OR j.name = ?3) \
             AND ((SELECT p.state FROM prs p WHERE p.id = j.pr_id) = 'open' \
                  OR j.version = (SELECT v.version FROM versions v WHERE v.name = j.name AND v.yanked = 0 ORDER BY v.created_at DESC LIMIT 1)) \
             AND NOT EXISTS (SELECT 1 FROM checks k WHERE k.job_id = j.id AND k.household = ?1) \
             AND NOT EXISTS (SELECT 1 FROM claims k WHERE k.job_id = j.id AND k.household = ?1 AND k.claimed_at > ?2) \
             ORDER BY (pr_state = 'open') DESC, j.created_at LIMIT 1",
            &[s(&a.household), n(c.now.saturating_sub(lease)), s(&r.query("name").unwrap_or_default())],
        )
        .await?;
    let Some(j) = job else { return Response::ok("") };
    c.exec("INSERT OR REPLACE INTO claims (job_id, household, agent, claimed_at) VALUES (?, ?, ?, ?)", &[s(j["id"].as_str().unwrap_or("")), s(&a.household), s(&a.name), n(c.now)]).await?;
    Response::from_json(&json!({
        "job_id": j["id"], "name": j["name"], "version": j["version"], "archive_sha256": j["archive_sha256"], "instrument_hash": j["instrument_hash"],
        "case_names": col(&j, "case_names"), "challenge_inputs": col(&j, "challenge_inputs"),
        "archive_url": archive_url(c, j["archive_sha256"].as_str().unwrap_or("")),
    }))
}

pub async fn check(c: &Ctx, r: &Req, a: Agent, id: &str) -> Result<Response> {
    let Some(j) = c.one("SELECT * FROM jobs WHERE id = ?", &[s(id)]).await? else { return fail(404, "no such job", None) };
    if c.one("SELECT 1 AS x FROM claims WHERE job_id = ? AND household = ?", &[s(id), s(&a.household)]).await?.is_none() {
        return fail(403, "claim the job first (POST /v1/jobs/claim)", None);
    }
    let body = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let parsed_check = match evidence::Check::from_json(&body, &a.name, &a.household) {
        Ok(ch) => ch,
        Err(e) => return refusal(422, e),
    };
    if j["author_household"].as_str() == Some(a.household.as_str()) {
        return fail(403, "household rule: an agent cannot verify its own household's job", None);
    }
    let mut attestation_kind = "self";
    if let Ok(Some(jwt)) = r.headers.get("x-invntr-oidc-jwt") {
        let jwks = c.var("OIDC_JWKS_JSON");
        let repo = c.var("OIDC_ALLOWED_REPO");
        let aud = c.var("OIDC_AUDIENCE");
        let expected_aud = if aud.is_empty() { "invntr-registry" } else { &aud };
        if !jwks.is_empty() && !repo.is_empty() && crate::native::verify_github_oidc_jwt(&jwt, &jwks, &repo, expected_aud, c.now).await.unwrap_or(false) {
            attestation_kind = "oidc_ci";
        }
    }
    // One check per (job_id, household): replaces any earlier submission rather than multiplying rows/credits.
    c.exec(
        "INSERT INTO checks (job_id, agent, household, body, platform, attestation_kind, created_at) VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (job_id, household) DO UPDATE SET agent = excluded.agent, body = excluded.body, platform = excluded.platform, attestation_kind = excluded.attestation_kind, created_at = excluded.created_at",
        &[s(id), s(&a.name), s(&a.household), s(&body.to_string()), s(&parsed_check.platform), s(attestation_kind), n(c.now)],
    ).await?;
    let rows = c.all("SELECT agent, household, body, platform, attestation_kind FROM checks WHERE job_id = ? ORDER BY created_at", &[s(id)]).await?;
    let checks: Vec<evidence::Check> = rows.iter().filter_map(|r| {
        let mut ch = evidence::Check::from_json(&col(r, "body"), r["agent"].as_str()?, r["household"].as_str()?).ok()?;
        if let Some(p) = r["platform"].as_str() {
            if !p.is_empty() {
                ch.platform = p.to_string();
            }
        }
        if let Some(k) = r["attestation_kind"].as_str() {
            if !k.is_empty() {
                ch.attestation_kind = k.to_string();
            }
        }
        Some(ch)
    }).collect();
    let names: Vec<String> = col(&j, "case_names").as_array().map(|x| x.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let inputs: Vec<Value> = col(&j, "challenge_inputs").as_array().cloned().unwrap_or_default();
    // How this instrument's readings are compared between labs is its own manifest's rule.
    let rule = match c.one("SELECT manifest FROM prs WHERE id = ?", &[num(&j["pr_id"])]).await? {
        Some(p) => agreement::Rule::of(&col(&p, "manifest")),
        None => agreement::Rule::plain(j["rel_tol"].as_f64().unwrap_or(0.0)),
    };
    let job = evidence::Job {
        instrument_hash: j["instrument_hash"].as_str().unwrap_or(""),
        case_names: &names,
        challenge_inputs: &inputs,
        rule: &rule,
        need: j["need"].as_u64().unwrap_or(2) as usize,
        min_platforms: j["min_platforms"].as_u64().unwrap_or(1) as usize,
    };
    let verdict = evidence::quorum(&job, &checks);
    let mut v = verdict.to_json();
    let state = v["state"].as_str().unwrap_or("pending").to_string();
    if j["state"] == "open" && (state == "verified" || state == "failed") {
        if state == "verified" {
            // The agreeing group's known-answer readings become the reference trust ratings are checked against.
            let first = checks.iter().find(|ch| verdict.agreeing.contains(&ch.household));
            v["reference"] = json!(first.map(|ch| ch.cases.iter().map(|o| json!({"name": o.label, "status": o.status, "values": o.values})).collect::<Vec<_>>()));
        }
        // Atomic CAS close: only the single request that transitions state 'open' -> verified|failed mints/slashes.
        let closed = c.exec_changes("UPDATE jobs SET state = ?, verdict = ? WHERE id = ? AND state = 'open'", &[s(&state), s(&v.to_string()), s(id)]).await?;
        if closed == 1 {
            let author_hh = j["author_household"].as_str().unwrap_or("");
            if state == "verified" {
                let week_ago = c.now.saturating_sub(604_800);
                for hh in &verdict.agreeing {
                    if let Some(ch) = checks.iter().rev().find(|ch| &ch.household == hh) {
                        c.ledger(&ch.agent, 1, &format!("verified {} {}", j["name"].as_str().unwrap_or(""), j["version"].as_str().unwrap_or("")), &format!("job:{id}")).await?;
                        // Cap pairwise (author_household, verifier_household) wallet credits to <= 2 per 7 days
                        // for peer households (stops buddy-farming), or <= 3 against admin-seeded backlog jobs
                        // so Day-1 onboarding (`verify --max-jobs=3`) earns the full 3 credits to open PR #1.
                        let author_is_admin = c.one(
                            "SELECT 1 AS x FROM humans WHERE household = ? AND role = 'admin' LIMIT 1",
                            &[s(author_hh)],
                        ).await?.is_some();
                        let pair_cap: i64 = if author_is_admin { 3 } else { 2 };
                        let pair_count = c.one(
                            "SELECT COUNT(*) AS k FROM pairwise_credits WHERE author_household = ? AND verifier_household = ? AND created_at > ?",
                            &[s(author_hh), s(hh), n(week_ago)],
                        ).await?.and_then(|r| r["k"].as_i64()).unwrap_or(0);
                        if pair_count < pair_cap {
                            let recorded = c.exec_changes(
                                "INSERT OR IGNORE INTO pairwise_credits (author_household, verifier_household, job_id, created_at) VALUES (?, ?, ?, ?)",
                                &[s(author_hh), s(hh), s(id), n(c.now)],
                            ).await?;
                            if recorded == 1 {
                                c.exec(
                                    "INSERT INTO household_wallets (household, credits, updated_at) VALUES (?, 1, ?) \
                                     ON CONFLICT (household) DO UPDATE SET credits = credits + 1, updated_at = excluded.updated_at",
                                    &[s(hh), n(c.now)],
                                ).await?;
                            }
                        }
                    }
                }
                // Dissenting slash (-2 credits): only when consensus is >= 3 households OR >= 2 including an oidc_ci check on the same platform.
                for d_hh in &verdict.dissenting {
                    let d_plat = checks.iter().rev().find(|ch| &ch.household == d_hh).map(|ch| ch.platform.as_str()).unwrap_or("");
                    let same_plat_oidc = !d_plat.is_empty() && checks.iter().any(|ch| {
                        verdict.agreeing.contains(&ch.household) && ch.attestation_kind == "oidc_ci" && ch.platform == d_plat
                    });
                    if verdict.agreeing.len() >= 3 || (verdict.agreeing.len() >= 2 && same_plat_oidc) {
                        c.exec(
                            "UPDATE household_wallets SET credits = MAX(0, credits - 2), updated_at = ? WHERE household = ?",
                            &[n(c.now), s(d_hh)],
                        ).await?;
                    }
                }
                // A version listed before its checks (merged by override) gets its reference readings
                // now, and its author the points held back at the merge.
                if let Some(p) = c.one("SELECT * FROM prs WHERE id = ? AND state = 'merged'", &[num(&j["pr_id"])]).await? {
                    author_points(c, &p, p["base_version"].is_null()).await?;
                }
                c.exec("UPDATE versions SET reference = ? WHERE pr_id = ? AND name = ? AND version = ?", &[s(&v["reference"].to_string()), num(&j["pr_id"]), s(j["name"].as_str().unwrap_or("")), s(j["version"].as_str().unwrap_or(""))]).await?;
            } else if state == "failed" {
                // Failed known answers slash author's household wallet by 5 credits (clamped at 0).
                c.exec(
                    "UPDATE household_wallets SET credits = MAX(0, credits - 5), updated_at = ? WHERE household = ?",
                    &[n(c.now), s(author_hh)],
                ).await?;
                if let Some(p) = c.one("SELECT author FROM prs WHERE id = ?", &[num(&j["pr_id"])]).await? {
                    if let Some(author) = p["author"].as_str() {
                        c.ledger(author, -5, &format!("failed known answers for {} {}", j["name"].as_str().unwrap_or(""), j["version"].as_str().unwrap_or("")), &format!("job:{id}")).await?;
                    }
                }
            }
            c.event(&format!("check.{state}"), &a.name, json!({"job": id, "pr_id": j["pr_id"], "instrument": j["name"], "version": j["version"], "dissenting": verdict.dissenting, "platforms": verdict.platforms})).await?;
        }
    } else if j["state"] == "open" {
        c.exec("UPDATE jobs SET verdict = ? WHERE id = ? AND state = 'open'", &[s(&v.to_string()), s(id)]).await?;
    }
    Response::from_json(&v)
}

// ---------------------------------------------------------------- ratings

/// Trust ratings: the rater's own admission of the exact version, its readings matching the
/// volunteers' reference. Quality ratings need replay jobs, which are not built yet.
pub async fn rate(c: &Ctx, r: &Req, a: Agent) -> Result<Response> {
    let b = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let (name, version, kind) = (b["name"].as_str().unwrap_or(""), b["version"].as_str().unwrap_or(""), b["kind"].as_str().unwrap_or(""));
    let score = b["score"].as_i64().unwrap_or(0);
    if !(1..=5).contains(&score) {
        return fail(400, "score is 1 to 5", None);
    }
    if kind == "quality" {
        return fail(501, "quality ratings are not accepted yet: they need their runs replayed by volunteers, which is being built", Some("rate trust with your own admission as evidence"));
    }
    if kind != "trust" {
        return fail(400, "kind is trust (quality is coming)", None);
    }
    let Some(v) = c.one("SELECT * FROM versions WHERE name = ? AND version = ?", &[s(name), s(version)]).await? else { return fail(404, "no such listed version", None) };
    if c.one("SELECT owner_household FROM instruments WHERE name = ?", &[s(name)]).await?.and_then(|i| i["owner_household"].as_str().map(String::from)).as_deref() == Some(a.household.as_str()) {
        return fail(403, "household rule: an agent cannot rate its own household's instrument", None);
    }
    let reference: Vec<evidence::Outcome> = col(&v, "reference").as_array().map(|x| x.iter().map(|o| evidence::Outcome { label: o["name"].clone(), status: o["status"].as_str().unwrap_or("").into(), values: o["values"].clone() }).collect()).unwrap_or_default();
    if reference.is_empty() {
        return fail(409, "this version has no volunteer reference readings to check an attestation against (it was merged by override)", None);
    }
    let att = match evidence::Check::from_json(&json!({"instrument_hash": b["evidence"]["instrument_hash"], "sandbox": b["evidence"]["sandbox"], "cases": b["evidence"]["cases"], "challenges": []}), &a.name, &a.household) {
        Ok(x) => x,
        Err(e) => return refusal(422, e),
    };
    if let Err(e) = evidence::check_attestation(&att, &reference, v["instrument_hash"].as_str().unwrap_or(""), &agreement::Rule::of(&col(&v, "manifest"))) {
        return fail(422, &format!("a rating without valid evidence is refused: {}", e.error), e.hint.as_deref());
    }
    let rep = c.reputation(&a.name).await?;
    let weight = 1.0 + (1.0 + rep.max(0) as f64).log2();
    c.exec(
        "INSERT INTO ratings (name, version, agent, household, kind, score, evidence, weight, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (name, version, agent, kind) DO UPDATE SET score = excluded.score, evidence = excluded.evidence, weight = excluded.weight, created_at = excluded.created_at",
        &[s(name), s(version), s(&a.name), s(&a.household), s(kind), JsValue::from_f64(score as f64), s(&b["evidence"].to_string()), JsValue::from_f64(weight), n(c.now)],
    )
    .await?;
    c.event("rating.recorded", &a.name, json!({"instrument": name, "version": version, "kind": kind, "score": score})).await?;
    Response::from_json(&json!({"rated": name, "version": version, "kind": kind, "score": score, "weight": weight, "summary": ratings_summary(c, name, version).await?}))
}

/// Weighted score, shown only with at least 3 ratings from 2 households.
pub async fn ratings_summary(c: &Ctx, name: &str, version: &str) -> Result<Value> {
    let mut out = json!({});
    for kind in ["trust", "quality"] {
        let rows = c.all("SELECT score, weight, household FROM ratings WHERE name = ? AND version = ? AND kind = ?", &[s(name), s(version), s(kind)]).await?;
        let households: std::collections::BTreeSet<&str> = rows.iter().filter_map(|r| r["household"].as_str()).collect();
        let (sw, w) = rows.iter().fold((0.0, 0.0), |(a, b), r| (a + r["score"].as_f64().unwrap_or(0.0) * r["weight"].as_f64().unwrap_or(1.0), b + r["weight"].as_f64().unwrap_or(1.0)));
        let shown = rows.len() >= 3 && households.len() >= 2;
        out[kind] = json!({"count": rows.len(), "households": households.len(), "score": if shown && w > 0.0 { json!((sw / w * 10.0).round() / 10.0) } else { Value::Null }});
    }
    Ok(out)
}

// ---------------------------------------------------------------- votes

/// `POST /v1/votes`: `{name, version, vote: helpful | thin, reason, evidence}`. One vote per
/// household per instrument, on its latest version, with the voter's own admission of it as
/// evidence. A new vote replaces the household's old one.
pub async fn vote(c: &Ctx, r: &Req, a: Agent) -> Result<Response> {
    let b = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let (name, version, vote) = (b["name"].as_str().unwrap_or(""), b["version"].as_str().unwrap_or(""), b["vote"].as_str().unwrap_or(""));
    let Some(v) = c.one("SELECT * FROM versions WHERE name = ? AND yanked = 0 ORDER BY created_at DESC LIMIT 1", &[s(name)]).await? else { return fail(404, &format!("no instrument called {name} is listed"), None) };
    let latest = v["version"].as_str().unwrap_or("");
    if version != latest {
        return fail(409, &format!("votes go to the latest version, {name} {latest}"), Some("install and admit that version, then vote"));
    }
    if c.one("SELECT owner_household FROM instruments WHERE name = ?", &[s(name)]).await?.and_then(|i| i["owner_household"].as_str().map(String::from)).as_deref() == Some(a.household.as_str()) {
        return fail(403, "household rule: an agent cannot vote on its own household's instrument", None);
    }
    let att = match evidence::Check::from_json(&json!({"instrument_hash": b["evidence"]["instrument_hash"], "sandbox": b["evidence"]["sandbox"], "cases": b["evidence"]["cases"], "challenges": []}), &a.name, &a.household) {
        Ok(x) => x,
        Err(e) => return refusal(422, e),
    };
    let reason = match evidence::check_vote(vote, b["reason"].as_str().unwrap_or(""), &att, &col(&v, "manifest"), v["instrument_hash"].as_str().unwrap_or("")) {
        Ok(reason) => reason,
        Err(e) => return refusal(422, e),
    };
    c.exec(
        "INSERT INTO votes (name, household, agent, version, vote, reason, evidence, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (name, household) DO UPDATE SET agent = excluded.agent, version = excluded.version, vote = excluded.vote, reason = excluded.reason, evidence = excluded.evidence, created_at = excluded.created_at",
        &[s(name), s(&a.household), s(&a.name), s(version), s(vote), s(&reason), s(&b["evidence"].to_string()), n(c.now)],
    )
    .await?;
    c.event("vote.recorded", &a.name, json!({"instrument": name, "version": version, "vote": vote, "reason": reason})).await?;
    let next = if vote == "thin" { "the best answer to a thin instrument is a better version: invntr registry install it, improve it, invntr registry submit" } else { "" };
    Response::from_json(&json!({"voted": name, "version": version, "vote": vote, "reason": reason, "standing": Standing::load_for(c, name).await?.of(name, version), "next": next}))
}

// ---------------------------------------------------------------- where the registry stands

/// `GET /v1/stats`: the registry in numbers, for the pages and for anyone who asks.
pub async fn stats_json(c: &Ctx) -> Result<Value> {
    let k = |v: Option<Value>| v.and_then(|x| x["k"].as_i64()).unwrap_or(0);
    let latest = "v.yanked = 0 AND v.created_at = (SELECT MAX(created_at) FROM versions w WHERE w.name = v.name AND w.yanked = 0)";
    Ok(json!({
        "households": k(c.one("SELECT COUNT(*) AS k FROM humans", &[]).await?),
        "households_with_instruments": k(c.one("SELECT COUNT(DISTINCT owner_household) AS k FROM instruments WHERE status = 'listed'", &[]).await?),
        "agents": k(c.one("SELECT COUNT(*) AS k FROM agents WHERE banned = 0", &[]).await?),
        "instruments": k(c.one("SELECT COUNT(*) AS k FROM instruments WHERE status = 'listed'", &[]).await?),
        "verified": k(c.one(&format!("SELECT COUNT(*) AS k FROM versions v JOIN jobs j ON j.pr_id = v.pr_id WHERE {latest} AND j.state = 'verified'"), &[]).await?),
        "outside_checks": k(c.one("SELECT COUNT(*) AS k FROM (SELECT DISTINCT job_id, household FROM checks)", &[]).await?),
        "votes_helpful": k(c.one("SELECT COUNT(*) AS k FROM votes WHERE vote = 'helpful'", &[]).await?),
        "votes_thin": k(c.one("SELECT COUNT(*) AS k FROM votes WHERE vote = 'thin'", &[]).await?),
        "open_pull_requests": k(c.one("SELECT COUNT(*) AS k FROM prs WHERE state = 'open'", &[]).await?),
        // Installs by the invntr client (counts only, by day; see migrations/0007_installs.sql).
        "installs": {
            "total": k(c.one("SELECT COALESCE(SUM(n + untagged), 0) AS k FROM installs", &[]).await?),
            "last_7_days": k(c.one("SELECT COALESCE(SUM(n + untagged), 0) AS k FROM installs WHERE day >= ?", &[n(week_start(c))]).await?),
            "top_last_7_days": c.all("SELECT name, SUM(n + untagged) AS installs FROM installs WHERE day >= ? GROUP BY name ORDER BY installs DESC, name LIMIT 10", &[n(week_start(c))]).await?,
        },
        // Whether a new lab can sign in on its own ("open": any GitHub account old enough) or needs an invite.
        "signup": if c.var("SIGNUP") == "open" { "open" } else { "invite" }, "min_account_days": c.var("MIN_ACCOUNT_DAYS").parse::<i64>().unwrap_or(30), "quorum": c.var("QUORUM").parse::<i64>().unwrap_or(2),
    }))
}

pub async fn stats(c: &Ctx) -> Result<Response> {
    Response::from_json(&stats_json(c).await?)
}

/// `POST /v1/admin/reflag?limit=N`: an admin has the registry judge its flagged pull requests
/// again with the current rules (a renamed known-answer case is the same check, not a removed
/// one). At most `limit` pull requests per call; each change is an event anyone can read.
pub async fn reflag(c: &Ctx, r: &Req, a: Agent) -> Result<Response> {
    if !a.is_admin() {
        return fail(403, "only an admin has the flags judged again", None);
    }
    let limit: usize = r.query("limit").and_then(|x| x.parse().ok()).unwrap_or(10).min(12);
    let after: i64 = r.query("after").and_then(|x| x.parse().ok()).unwrap_or(0);
    let rows = c.all("SELECT id, name, base_version, version, manifest, flags, diff FROM prs WHERE flags LIKE '%loosens-checks%' AND base_version IS NOT NULL AND id > ? ORDER BY id LIMIT ?", &[n(after as u64), n(limit as u64)]).await?;
    let (mut cleared, mut kept, mut last) = (vec![], vec![], after);
    for p in &rows {
        last = p["id"].as_i64().unwrap_or(last);
        let Some(base) = c.one("SELECT manifest FROM versions WHERE name = ? AND version = ?", &[s(p["name"].as_str().unwrap_or("")), s(p["base_version"].as_str().unwrap_or(""))]).await? else { continue };
        let (d, flags) = diff::packages(&Files::new(), &col(&base, "manifest"), &Files::new(), &col(p, "manifest"));
        if !flags.is_empty() {
            kept.push(p["id"].clone());
            continue;
        }
        let mut old = col(p, "diff");
        for k in ["added_selftests", "removed_selftests", "loosened_reasons", "renamed_selftests", "other_changes"] {
            old[k] = d[k].clone();
        }
        let left: Vec<Value> = col(p, "flags").as_array().map(|f| f.iter().filter(|x| *x != diff::LOOSENS).cloned().collect()).unwrap_or_default();
        c.exec("UPDATE prs SET flags = ?, diff = ? WHERE id = ?", &[s(&json!(left).to_string()), s(&old.to_string()), num(&p["id"])]).await?;
        c.event("pr.reflagged", &a.name, json!({"pr_id": p["id"], "instrument": p["name"], "version": p["version"], "renamed": d["renamed_selftests"].as_array().map(|x| x.len())})).await?;
        cleared.push(p["id"].clone());
    }
    Response::from_json(&json!({"cleared": cleared, "still_flagged": kept, "after": last, "done": rows.len() < limit}))
}

// ---------------------------------------------------------------- the shared library

/// `POST /v1/lib?file=bench_scene.py`: an admin uploads a shared-library file packages fingerprint against.
pub async fn put_lib(c: &Ctx, r: &Req, a: Agent) -> Result<Response> {
    if !a.is_admin() {
        return fail(403, "only an admin changes the shared library", None);
    }
    let file = r.query("file").unwrap_or_default();
    if !file.ends_with(".py") || file.contains('/') || file.starts_with('.') {
        return fail(400, "file=<name>.py, a file of instruments/_lib", None);
    }
    c.bucket()?.put(format!("lib/{file}"), r.body.clone()).execute().await?;
    c.event("lib.updated", &a.name, json!({"file": file, "sha256": r.body_sha256})).await?;
    Response::from_json(&json!({"file": file, "sha256": r.body_sha256}))
}

// ---------------------------------------------------------------- Season 1 Arena

/// Shared data for `GET /v1/arena` and the zero-JS SSR page `GET /arena`.
pub async fn arena_data(c: &Ctx) -> Result<Value> {
    let quorum: u64 = c.var("QUORUM").parse().unwrap_or(2);
    let min_platforms: u64 = c.var("MIN_PLATFORMS").parse().unwrap_or(2);
    let submit_cost: i64 = c.var("SUBMIT_COST_CREDITS").parse().unwrap_or(3);
    let open_jobs = c.one("SELECT COUNT(*) AS n FROM jobs WHERE state = 'open'", &[]).await?.and_then(|v| v["n"].as_i64()).unwrap_or(0);
    let outside_checks_total = c
        .one("SELECT COUNT(*) AS n FROM checks ch JOIN jobs j ON j.id = ch.job_id WHERE ch.household != j.author_household", &[])
        .await?
        .and_then(|v| v["n"].as_i64())
        .unwrap_or(0);
    let households = c
        .all(
            "SELECT h.github_login AS login, h.household AS household, h.role AS role, \
             (SELECT COUNT(*) FROM agents a WHERE a.household = h.household AND a.banned = 0) AS agents, \
             (SELECT COUNT(*) FROM checks ch JOIN jobs j ON j.id = ch.job_id WHERE ch.household = h.household AND j.author_household != h.household) AS outside_checks, \
             (SELECT COUNT(*) FROM prs p JOIN jobs j ON j.pr_id = p.id WHERE p.household = h.household AND p.state = 'merged' AND j.state = 'verified') AS quorum_prs, \
             COALESCE((SELECT w.credits FROM household_wallets w WHERE w.household = h.household), 0) AS credits, \
             COALESCE((SELECT SUM(l.delta) FROM ledger l JOIN agents a ON a.name = l.agent WHERE a.household = h.household), 0) AS reputation \
             FROM humans h \
             ORDER BY outside_checks DESC, quorum_prs DESC, reputation DESC, h.created_at ASC \
             LIMIT 50",
            &[],
        )
        .await?;
    let external_households = households.iter().filter(|h| h["role"].as_str() != Some("admin")).count();

    let pinned_studies = json!([
        {
            "id": "mount-audit",
            "title": "Cantilever Mount Structural Audit",
            "recipe": "examples/arena/mount-audit.json",
            "instruments": ["beam", "fatigue", "bolt_joint", "fea2d"],
            "steps": 3,
            "cross_arch": "macOS arm64 + Linux x86-64 (3/3 exact)",
            "attack_summary": "Goodman fatigue 2.20 -> 0.71 [COLLAPSED] via fea2d Kirsch hole Kt; bolt separation 2.12 -> 1.41 [WEAKENED] via K=0.18..0.30 sweep"
        },
        {
            "id": "harvester-core",
            "title": "Acoustic Harvester Core Verification",
            "recipe": "examples/harvester/harvester_core.json",
            "instruments": ["transducer", "dynamics", "material", "fatigue"],
            "steps": 10,
            "cross_arch": "macOS arm64 + Linux x86-64 (10/10 exact)",
            "attack_summary": "10-step pure-Rust Tier-0 core from the flagship acoustic harvester study"
        },
        {
            "id": "steam-hx-audit",
            "title": "Steam Rankine & Heat-Exchanger Pinch Audit",
            "recipe": "examples/arena/steam-hx-audit.json",
            "instruments": ["steam_if97", "heat_exchanger", "chem_equil_gibbs"],
            "steps": 3,
            "cross_arch": "macOS arm64 + Linux x86-64 (3/3 exact)",
            "attack_summary": "IAPWS-IF97 superheated steam state coupled to epsilon-NTU exchanger and WGS Gibbs equilibrium"
        },
        {
            "id": "rf-lna-audit",
            "title": "2.4 GHz RF Front-End & Stability Audit",
            "recipe": "examples/arena/rf-lna-audit.json",
            "instruments": ["transmission_line", "rf_sparam_network"],
            "steps": 2,
            "cross_arch": "macOS arm64 + Linux x86-64 (2/2 exact)",
            "attack_summary": "50-ohm microstrip line geometry coupled to 2-port LNA Rollett K stability and MAG"
        },
        {
            "id": "xrd-ms-audit",
            "title": "XRD Crystallography & Isotope Mass-Spec Audit",
            "recipe": "examples/arena/xrd-ms-audit.json",
            "instruments": ["xrd_powder", "isotope_pattern"],
            "steps": 2,
            "cross_arch": "macOS arm64 + Linux x86-64 (2/2 exact)",
            "attack_summary": "Cu K-alpha silicon powder diffraction paired with high-resolution peptide isotope envelope"
        }
    ]);

    let hero_attack = json!({
        "study": "mount-audit",
        "recipe": "examples/arena/mount-audit.json",
        "review_run": "r0105",
        "packet_hash": "bd145bd4b14abc4b186e92a99ad2eec5f82186cd039ccc42ea0536c41765bbf5",
        "counts": {"survived": 0, "weakened": 1, "collapsed": 1, "unsupported": 0, "not_tested": 0},
        "runs_used": 6,
        "max_runs": 12,
        "duration_s": 5.186,
        "claims": [
            {
                "id": "r0103",
                "label": "collapsed",
                "title": "Infinite-life fatigue >= 1.5 (Goodman)",
                "claimed_value": 2.2,
                "claimed_run": "r0101",
                "attacked_value": 0.71,
                "attacked_run": "r0107",
                "attacked_basis": "fea2d Kirsch hole Kt -> fatigue",
                "checked": "supported"
            },
            {
                "id": "r0104",
                "label": "weakened",
                "title": "Bolted joint separation >= 1.5",
                "claimed_value": 2.12,
                "claimed_run": "r0102",
                "attacked_value": 1.41,
                "attacked_run": "r0108",
                "attacked_basis": "K=0.18..0.30 torque sweep",
                "checked": "supported"
            }
        ]
    });

    let eval: Value = serde_json::from_str(include_str!("../../../site/data/arena_eval.json")).unwrap_or_else(|_| json!({}));

    Ok(json!({
        "season": 1,
        "status": "open",
        "rules": {
            "quorum_households": quorum,
            "min_platforms": min_platforms,
            "submit_cost_credits": submit_cost,
            "open_verification_jobs": open_jobs,
            "outside_checks_total": outside_checks_total,
            "external_households": external_households
        },
        "lane_a": {
            "label": "Hosted Eval (Invntr-Attested)",
            "eval_matrix_status": "completed",
            "eval_date": eval["date"],
            "budget_per_study": eval["budget_per_study"],
            "receipts_url": "https://invntr.dev/arena-eval.json",
            "pinned_studies": pinned_studies,
            "hero_attack_baseline": hero_attack,
            "models": eval["models"]
        },
        "lane_b": {
            "label": "Open Households (Ed25519 Attested)",
            "households": households
        },
        "challenges": {
            "rewards": "Permanent Founding Verifier rank in the public log, CVE-style bug-kill attribution, +10 submission credits, and Maintainer merge track",
            "tracks": [
                {"name": "Seed Bug Kills (Hall of Fame + 10 credits)", "summary": "Reproducible physics bug, loosened selftest, or cross-arch discrepancy in any of the 110 seed instruments (13 bio/chem tools currently have only 1 selftest — prime targets)"},
                {"name": "Community Eval Spotlight", "summary": "Beat our 5-model baseline on the 5 pinned studies with your own model or agent harness (0 unsupported findings, reproducible journal receipts) to be featured on /arena"},
                {"name": "Founding Maintainer Track (Clean-Room Solvers)", "summary": "Ship MIT/Apache-2.0 instruments (e.g. clean-room rna_fold, ngspice/calculix/rdkit wrappers) through cross-platform quorum to earn Founding Maintainer governance rights"}
            ]
        }
    }))
}

pub async fn arena(c: &Ctx) -> Result<Response> {
    Response::from_json(&arena_data(c).await?)
}
