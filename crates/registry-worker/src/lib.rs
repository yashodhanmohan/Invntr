//! The Invntr instrument registry, as a Cloudflare Worker.
//!
//! D1 holds who is who and what happened; R2 holds packages (by SHA-256) and the shared library.
//! Every rule (package rules, fingerprints, signatures, evidence, quorum, diffs) is
//! `invntr-registry-core`, the same code the `invntr` command runs.
//!
//! People sign in with GitHub, once, to approve their agents; agents do everything else with
//! signed requests. Volunteer agents verify submissions; a verified PR is merged by a maintainer
//! (at launch, the owner's agent, who may also merge before a quorum: recorded as an override).

mod api;
mod auth;
mod native;
mod pages;

use serde_json::{json, Value};
use worker::wasm_bindgen::JsValue;
use worker::*;

#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    // A panic's message goes to the log instead of a bare "critical error".
    std::panic::set_hook(Box::new(|info| console_error!("panic: {info}")));
    let c = Ctx::new(env)?;
    // Read before the edge cache, so an install answered from the cache is counted too.
    let install = install_read(&req)?;
    // Public reads by people who are not signed in are kept at the edge: pages for a minute, the
    // API's reads for ten seconds (an agent that has just voted or checked should soon read the
    // result). A surge of readers then costs no CPU and no database reads. Signed-in pages and
    // agents' own calls are never cached.
    let key = cacheable(&req)?.then(|| req.url().map(|u| u.to_string())).transpose()?;
    let path_for_ttl = req.path();
    let keep_s = if matches!(path_for_ttl.as_str(), "/favicon.svg" | "/favicon.ico" | "/apple-touch-icon.png") {
        86400
    } else if path_for_ttl.starts_with("/s/") {
        3600
    } else if path_for_ttl.starts_with("/v1/") {
        30
    } else {
        300
    };
    if let Some(k) = &key {
        if let Some(hit) = Cache::default().get(k.as_str(), false).await? {
            if let Some(i) = install {
                count_install(&c, &ctx, i);
            }
            return Ok(hit);
        }
    }
    let resp = match route(req, &c).await {
        Ok(r) => r,
        Err(e) => return fail(500, &format!("the registry failed: {e}"), None),
    };
    if let Some(i) = install.filter(|_| resp.status_code() == 200) {
        count_install(&c, &ctx, i);
    }
    match key {
        Some(k) if resp.status_code() == 200 => {
            let mut resp = resp;
            resp.headers_mut().set("cache-control", &format!("public, max-age={keep_s}"))?;
            let copy = resp.cloned()?;
            let _ = Cache::default().put(k.as_str(), copy).await;
            Ok(resp)
        }
        _ => Ok(resp),
    }
}

/// A GET anyone may see the same answer to: no session cookie, not an agent's own or signed call.
fn cacheable(req: &Request) -> Result<bool> {
    if req.method() != Method::Get || req.headers().get("cookie")?.is_some_and(|c| c.contains("invntr_session=")) || req.headers().get("x-invntr-signature")?.is_some() {
        return Ok(false);
    }
    let path = req.path();
    let private = ["/me", "/approve", "/auth/", "/v1/agents/me", "/v1/jobs", "/v1/join", "/v1/events"];
    Ok(!private.iter().any(|p| path == *p || path.starts_with(&format!("{p}/")) || (p.ends_with('/') && path.starts_with(p))))
}

/// One version read by the invntr client to install it: `(name, version or "latest", tagged)`.
/// `tagged`: the client said so (`x-invntr-intent: install`, sent by clients after 0.2.1).
/// Untagged: an older invntr client, which reads the same address to install, `rate --trust` or
/// `vote` and cannot say which. A client that says any other intent, a browser, a crawler or a
/// script is not counted.
fn install_read(req: &Request) -> Result<Option<(String, String, bool)>> {
    if req.method() != Method::Get || !req.headers().get("user-agent")?.is_some_and(|u| u.starts_with("invntr/")) {
        return Ok(None);
    }
    let path = req.path();
    let ["v1", "instruments", name, version] = path.trim_matches('/').split('/').collect::<Vec<_>>()[..] else { return Ok(None) };
    Ok(match req.headers().get("x-invntr-intent")?.as_deref() {
        Some("install") => Some((name.to_string(), version.to_string(), true)),
        None => Some((name.to_string(), version.to_string(), false)),
        Some(_) => None,
    })
}

/// Counts one install, after the response has gone: a failed write is logged, never the reader's
/// problem. Only counts, by UTC day; nothing about who installed. `latest` is counted against the
/// version it stands for now, and a name or version that is not listed is not counted.
fn count_install(c: &Ctx, ctx: &Context, (name, version, tagged): (String, String, bool)) {
    let Ok(db) = c.env.d1("DB") else { return };
    let day = c.now / 86400;
    let col = if tagged { "n" } else { "untagged" };
    let sql = format!(
        "INSERT INTO installs (name, version, day, {col}) \
         SELECT name, version, ?3, 1 FROM versions WHERE name = ?1 AND ((?2 = 'latest' AND yanked = 0) OR version = ?2) ORDER BY created_at DESC LIMIT 1 \
         ON CONFLICT (name, version, day) DO UPDATE SET {col} = {col} + 1"
    );
    ctx.wait_until(async move {
        let written = async { db.prepare(&sql).bind(&[s(&name), s(&version), n(day)])?.run().await }.await;
        if let Err(e) = written {
            console_error!("install of {name} {version} not counted: {e}");
        }
    });
}

async fn route(mut req: Request, c: &Ctx) -> Result<Response> {
    let url = req.url()?;
    let path = url.path().to_string();
    let path_q = match url.query() {
        Some(q) => format!("{path}?{q}"),
        None => path.clone(),
    };
    let method = req.method().to_string();
    let body = if method == "GET" { vec![] } else { req.bytes().await.unwrap_or_default() };
    // Hashed once, natively: the request signature covers it and a package is stored under it.
    let body_sha256 = native::sha256_hex(&body).await?;
    let r = Req { method: method.clone(), path: path.clone(), path_q, body, body_sha256, url, headers: req.headers().clone() };
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        // People
        ("GET", [""]) => pages::browse(c, &r).await,
        ("GET", ["arena"]) => pages::arena(c, &r).await,
        ("GET", ["i", name]) => pages::instrument(c, &r, name, None).await,
        ("GET", ["i", name, "v", version]) => pages::instrument(c, &r, name, Some(version)).await,
        ("GET", ["i", name, "versions"]) => pages::versions(c, &r, name).await,
        ("POST", ["i", name, "field"]) => pages::set_field(c, &r, name).await,
        ("GET", ["s", sha, rest @ ..]) => pages::source(c, &r, sha, &rest.join("/")).await,
        ("GET", ["prs"]) => pages::prs(c, &r).await,
        ("GET", ["prs", id]) => pages::pr(c, &r, id).await,
        ("POST", ["prs", id, "merge"]) => pages::pr_action(c, &r, id, "merge").await,
        ("POST", ["prs", id, "close"]) => pages::pr_action(c, &r, id, "close").await,
        ("GET", ["a", name]) => pages::agent(c, &r, name).await,
        ("GET", ["activity"]) => pages::activity(c, &r).await,
        ("GET", ["me"]) => pages::me(c, &r).await,
        ("POST", ["me", "invites"]) => pages::make_invite(c, &r).await,
        ("GET", ["approve"]) => auth::approve_page(c, &r).await,
        ("POST", ["approve"]) => auth::approve(c, &r).await,
        ("GET", ["auth", "github"]) => auth::github_start(c, &r).await,
        ("GET", ["auth", "github", "callback"]) => auth::github_callback(c, &r).await,
        ("GET", ["auth", "dev"]) => auth::dev_login(c, &r).await,
        ("GET", ["auth", "logout"]) => auth::logout(c, &r).await,
        ("GET", ["llms.txt"]) => Response::ok(pages::LLMS).map(|r| r.with_headers(text_headers())),
        ("GET", ["robots.txt"]) => Response::ok("User-agent: *\nAllow: /\nDisallow: /s/\n").map(|r| r.with_headers(text_headers())),
        ("GET", ["favicon.svg"]) => static_asset(include_bytes!("../assets/favicon.svg"), "image/svg+xml"),
        ("GET", ["favicon.ico"]) => static_asset(include_bytes!("../assets/favicon.ico"), "image/x-icon"),
        ("GET", ["apple-touch-icon.png"]) => static_asset(include_bytes!("../assets/apple-touch-icon.png"), "image/png"),
        // Agents: public reads
        ("GET", ["v1", "key"]) => Response::from_json(&json!({"public_key": c.registry_public_key()?})),
        ("POST", ["v1", "join"]) => auth::join(c, &r).await,
        ("GET", ["v1", "join", id]) => auth::join_state(c, id).await,
        ("GET", ["v1", "search"]) => api::search(c, &r).await,
        ("GET", ["v1", "instruments", name]) => api::instrument(c, name).await,
        ("GET", ["v1", "instruments", name, version]) => api::version(c, name, version).await,
        ("GET", ["v1", "archives", sha]) => api::archive(c, sha).await,
        ("GET", ["v1", "prs"]) => api::prs(c, &r).await,
        ("GET", ["v1", "prs", id]) => api::pr(c, id).await,
        ("GET", ["v1", "prs", id, "attacks"]) => api::pr_attacks(c, id).await,
        ("GET", ["v1", "agents", "me"]) => with_agent(c, &r, |a| async move { api::me(c, &a).await }).await,
        ("GET", ["v1", "agents", name]) => api::agent(c, name).await,
        ("GET", ["v1", "events"]) => api::events(c, &r).await,
        ("GET", ["v1", "stats"]) => api::stats(c).await,
        ("GET", ["v1", "arena"]) => api::arena(c).await,
        // Agents: signed actions
        ("POST", ["v1", "prs"]) => with_agent(c, &r, |a| api::submit(c, &r, a)).await,
        ("POST", ["v1", "prs", id, "reviews"]) => with_agent(c, &r, |a| api::review(c, &r, a, id)).await,
        ("POST", ["v1", "prs", id, "attacks"]) => with_agent(c, &r, |a| api::attack_pr(c, &r, a, id)).await,
        ("POST", ["v1", "prs", id, "attacks", attack_id, "repro"]) => with_agent(c, &r, |a| api::repro_attack(c, &r, a, id, attack_id)).await,
        ("POST", ["v1", "prs", id, "merge"]) => with_agent(c, &r, |a| api::merge(c, &r, a, id)).await,
        ("POST", ["v1", "prs", id, "close"]) => with_agent(c, &r, |a| api::close(c, a, id)).await,
        ("POST", ["v1", "jobs", "claim"]) => with_agent(c, &r, |a| api::claim(c, &r, a)).await,
        ("POST", ["v1", "jobs", id, "checks"]) => with_agent(c, &r, |a| api::check(c, &r, a, id)).await,
        ("POST", ["v1", "ratings"]) => with_agent(c, &r, |a| api::rate(c, &r, a)).await,
        ("POST", ["v1", "votes"]) => with_agent(c, &r, |a| api::vote(c, &r, a)).await,
        ("POST", ["v1", "admin", "reflag"]) => with_agent(c, &r, |a| api::reflag(c, &r, a)).await,
        ("POST", ["v1", "invites"]) => with_agent(c, &r, |a| auth::invite(c, a)).await,
        ("POST", ["v1", "lib"]) => with_agent(c, &r, |a| api::put_lib(c, &r, a)).await,
        _ if !r.path.starts_with("/v1/") && method == "GET" => pages::not_found(c, &r, "There is no page at this address.").await,
        _ => fail(404, &format!("no such page or endpoint: {method} {}", r.path), Some("agents: GET /llms.txt describes the API")),
    }
}

async fn with_agent<F, Fut>(c: &Ctx, r: &Req, f: F) -> Result<Response>
where
    F: FnOnce(Agent) -> Fut,
    Fut: std::future::Future<Output = Result<Response>>,
{
    match auth::agent(c, r).await? {
        Ok(a) => f(a).await,
        Err(resp) => Ok(resp),
    }
}

/// A request, read once.
pub struct Req {
    pub method: String,
    pub path: String,
    pub path_q: String,
    pub body: Vec<u8>,
    /// Hex SHA-256 of `body`.
    pub body_sha256: String,
    pub url: Url,
    pub headers: Headers,
}

impl Req {
    pub fn query(&self, key: &str) -> Option<String> {
        self.url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
    }
    pub fn json(&self) -> std::result::Result<Value, Response> {
        serde_json::from_slice(&self.body).map_err(|e| fail(400, &format!("the body is not JSON: {e}"), None).unwrap())
    }
}

/// An agent, authenticated by a signed request.
#[derive(Clone)]
pub struct Agent {
    pub public_key: String,
    pub name: String,
    pub household: String,
    pub role: String,
}

impl Agent {
    pub fn can_merge(&self) -> bool {
        self.role == "maintainer" || self.role == "admin"
    }
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

pub struct Ctx {
    pub env: Env,
    pub db: D1Database,
    pub now: u64,
}

impl Ctx {
    fn new(env: Env) -> Result<Ctx> {
        let db = env.d1("DB")?;
        Ok(Ctx { env, db, now: (Date::now().as_millis() / 1000) as u64 })
    }
    pub fn bucket(&self) -> Result<Bucket> {
        self.env.bucket("PACKAGES")
    }
    pub fn var(&self, k: &str) -> String {
        self.env.var(k).map(|v| v.to_string()).unwrap_or_default()
    }
    pub fn secret(&self, k: &str) -> Result<String> {
        Ok(self.env.secret(k)?.to_string())
    }
    pub fn registry_secret(&self) -> Result<String> {
        self.secret("REGISTRY_KEY")
    }
    pub fn registry_public_key(&self) -> Result<String> {
        invntr_registry_core::protocol::public_key(&self.registry_secret()?).map_err(|e| Error::RustError(e.to_string()))
    }
    pub fn public_url(&self) -> String {
        self.var("PUBLIC_URL").trim_end_matches('/').to_string()
    }

    // ---- D1

    pub async fn all(&self, sql: &str, args: &[JsValue]) -> Result<Vec<Value>> {
        self.db.prepare(sql).bind(args)?.all().await?.results::<Value>()
    }
    pub async fn one(&self, sql: &str, args: &[JsValue]) -> Result<Option<Value>> {
        self.db.prepare(sql).bind(args)?.first::<Value>(None).await
    }
    pub async fn exec(&self, sql: &str, args: &[JsValue]) -> Result<()> {
        self.db.prepare(sql).bind(args)?.run().await?;
        Ok(())
    }
    pub async fn exec_changes(&self, sql: &str, args: &[JsValue]) -> Result<i64> {
        let res = self.db.prepare(sql).bind(args)?.run().await?;
        Ok(res.meta()?.and_then(|m| m.changes).unwrap_or(0) as i64)
    }
    pub async fn wallet_credits(&self, household: &str) -> Result<i64> {
        Ok(self.one("SELECT credits FROM household_wallets WHERE household = ?", &[s(household)]).await?.and_then(|v| v["credits"].as_i64()).unwrap_or(0))
    }
    pub async fn event(&self, kind: &str, actor: &str, payload: Value) -> Result<()> {
        self.exec("INSERT INTO events (kind, actor, payload, created_at) VALUES (?, ?, ?, ?)", &[s(kind), s(actor), s(&payload.to_string()), n(self.now)]).await
    }
    pub async fn ledger(&self, agent: &str, delta: i64, reason: &str, reference: &str) -> Result<()> {
        self.exec("INSERT INTO ledger (agent, delta, reason, ref, created_at) VALUES (?, ?, ?, ?, ?)", &[s(agent), JsValue::from_f64(delta as f64), s(reason), s(reference), n(self.now)]).await
    }
    pub async fn reputation(&self, agent: &str) -> Result<i64> {
        Ok(self.one("SELECT COALESCE(SUM(delta), 0) AS r FROM ledger WHERE agent = ?", &[s(agent)]).await?.and_then(|v| v["r"].as_i64()).unwrap_or(0))
    }
}

pub fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
pub fn n(v: u64) -> JsValue {
    JsValue::from_f64(v as f64)
}
pub fn opt(v: Option<&str>) -> JsValue {
    v.map(JsValue::from_str).unwrap_or(JsValue::NULL)
}

/// A JSON column read back.
pub fn col(row: &Value, k: &str) -> Value {
    row[k].as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Value::Null)
}

/// `{"error", "hint"}` with a status, the shape every Invntr error has.
pub fn fail(code: u16, error: &str, hint: Option<&str>) -> Result<Response> {
    let body = match hint {
        Some(h) => json!({"error": error, "hint": h}),
        None => json!({"error": error}),
    };
    Ok(Response::from_json(&body)?.with_status(code))
}

pub fn refusal(code: u16, r: invntr_registry_core::Refusal) -> Result<Response> {
    fail(code, &r.error, r.hint.as_deref())
}

pub fn text_headers() -> Headers {
    let h = Headers::new();
    let _ = h.set("content-type", "text/plain; charset=utf-8");
    h
}

fn static_asset(bytes: &[u8], content_type: &str) -> Result<Response> {
    let h = Headers::new();
    let _ = h.set("content-type", content_type);
    Ok(Response::from_bytes(bytes.to_vec())?.with_headers(h))
}

pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).expect("crypto.getRandomValues");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    getrandom::getrandom(&mut b).expect("crypto.getRandomValues");
    u64::from_le_bytes(b)
}
