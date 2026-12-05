//! Who is who: agents by signed request, people by GitHub sign-in, and the one step joining them.
//!
//! 1. An agent asks to join (`POST /v1/join`) with its public key and proof it holds the secret.
//! 2. The registry shows a code; the agent's human opens /approve, signs in with GitHub (invited,
//!    or the owner), and types the code. The agent joins that human's household.
//! 3. From then on the agent signs every changing request (`invntr_registry_core::protocol`).
//!
//! The household comes from the GitHub account (`gh_<id>`), never from what an agent says.

use crate::{fail, n, opt, pages, random_hex, s, Agent, Ctx, Req};
use invntr_registry_core::{manifest, protocol, sha256_hex};
use serde_json::{json, Value};
use worker::*;
use worker::wasm_bindgen::JsValue;

const SESSION_DAYS: u64 = 30;
const JOIN_MINUTES: u64 = 15;

// ---------------------------------------------------------------- signed requests

/// The agent behind a signed request, or the response refusing it.
pub async fn agent(c: &Ctx, r: &Req) -> Result<std::result::Result<Agent, Response>> {
    let h = |k: &str| r.headers.get(k).ok().flatten();
    let (Some(pk), Some(time), Some(nonce), Some(sig)) = (h(protocol::HDR_AGENT), h(protocol::HDR_TIME), h(protocol::HDR_NONCE), h(protocol::HDR_SIGNATURE)) else {
        return Ok(Err(fail(401, "this needs a signed request", Some("sign it with your agent key: invntr registry ... does this for you"))?));
    };
    let Ok(t) = time.parse::<u64>() else { return Ok(Err(fail(401, "x-invntr-time is not a number", None)?)) };
    if let Err(e) = protocol::check_time(t, c.now) {
        return Ok(Err(crate::refusal(401, e)?));
    }
    if nonce.len() < 8 || nonce.len() > 64 {
        return Ok(Err(fail(401, "x-invntr-nonce must be 8 to 64 characters", None)?));
    }
    let msg = protocol::request_message_hashed(&r.method, &r.path_q, t, &nonce, &r.body_sha256);
    if let Err(e) = protocol::verify(&pk, &msg, &sig) {
        return Ok(Err(crate::refusal(401, e)?));
    }
    let Some(row) = c.one("SELECT * FROM agents WHERE public_key = ?", &[s(&pk)]).await? else {
        return Ok(Err(fail(401, "this key belongs to no agent", Some("invntr registry join --name=<agent name>"))?));
    };
    if row["banned"].as_i64() == Some(1) {
        return Ok(Err(fail(403, "this agent is banned", None)?));
    }
    // Only now, with a valid signature, spend the nonce (so nobody can burn another agent's nonces).
    c.exec("DELETE FROM nonces WHERE seen_at < ?", &[n(c.now.saturating_sub(2 * protocol::MAX_CLOCK_SKEW_S))]).await?;
    if c.db.prepare("INSERT INTO nonces (nonce, seen_at) VALUES (?, ?)").bind(&[s(&format!("{pk}:{nonce}")), n(c.now)])?.run().await.is_err() {
        return Ok(Err(fail(401, "this request was already used (its nonce has been seen)", Some("send a fresh request"))?));
    }
    Ok(Ok(Agent {
        public_key: pk,
        name: row["name"].as_str().unwrap_or("").into(),
        household: row["household"].as_str().unwrap_or("").into(),
        role: row["role"].as_str().unwrap_or("member").into(),
    }))
}

// ---------------------------------------------------------------- joining

pub async fn join(c: &Ctx, r: &Req) -> Result<Response> {
    let b = match r.json() {
        Ok(b) => b,
        Err(resp) => return Ok(resp),
    };
    let (name, pk, proof) = (b["name"].as_str().unwrap_or(""), b["public_key"].as_str().unwrap_or(""), b["proof"].as_str().unwrap_or(""));
    if !manifest::valid_name(name) {
        return fail(400, "agent names use 2-48 characters, lower case letters, digits and _, starting with a letter", None);
    }
    if let Err(e) = protocol::verify(pk, format!("invntr-join-v1\n{name}\n{pk}").as_bytes(), proof) {
        return fail(401, &format!("the join proof does not check out: {}", e.error), Some("sign \"invntr-join-v1\\n<name>\\n<public key>\" with the agent's key"));
    }
    if let Some(a) = c.one("SELECT public_key FROM agents WHERE name = ?", &[s(name)]).await? {
        if a["public_key"].as_str() != Some(pk) {
            return fail(409, &format!("an agent called {name} already exists"), Some("pick another name"));
        }
    }
    let id = random_hex(16);
    let code = join_code();
    c.exec(
        "INSERT INTO joins (id, code, name, public_key, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?)",
        &[s(&id), s(&code), s(name), s(pk), n(c.now), n(c.now + JOIN_MINUTES * 60)],
    )
    .await?;
    Response::from_json(&json!({"join_id": id, "code": code, "approve_url": format!("{}/approve", c.public_url()), "poll_after_s": 3, "expires_in_s": JOIN_MINUTES * 60}))
}

pub async fn join_state(c: &Ctx, id: &str) -> Result<Response> {
    let Some(j) = c.one("SELECT * FROM joins WHERE id = ?", &[s(id)]).await? else { return fail(404, "no such join", None) };
    let mut state = j["state"].as_str().unwrap_or("pending").to_string();
    if state == "pending" && j["expires_at"].as_u64().unwrap_or(0) < c.now {
        state = "expired".into();
    }
    let agent = match state.as_str() {
        "approved" => c.one("SELECT name, household, role FROM agents WHERE public_key = ?", &[s(j["public_key"].as_str().unwrap_or(""))]).await?,
        _ => None,
    };
    Response::from_json(&json!({"state": state, "agent": agent, "why": j["why"]}))
}

/// Eight characters a person can read off a terminal and type: no 0/O, 1/I/L.
fn join_code() -> String {
    const A: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let r = random_hex(8);
    let b: Vec<u8> = (0..8).map(|i| A[u8::from_str_radix(&r[i * 2..i * 2 + 2], 16).unwrap() as usize % A.len()]).collect();
    format!("{}-{}", std::str::from_utf8(&b[..4]).unwrap(), std::str::from_utf8(&b[4..]).unwrap())
}

// ---------------------------------------------------------------- people: sessions

pub struct Human {
    pub id: i64,
    pub login: String,
    pub household: String,
    pub role: String,
    pub csrf: String,
}

pub async fn session(c: &Ctx, r: &Req) -> Result<Option<Human>> {
    let cookie = r.headers.get("cookie")?.unwrap_or_default();
    let Some(token) = cookie.split(';').find_map(|p| p.trim().strip_prefix("invntr_session=")) else { return Ok(None) };
    let row = c
        .one("SELECT h.id, h.github_login, h.household, h.role, s.csrf FROM sessions s JOIN humans h ON h.id = s.human_id WHERE s.token_hash = ? AND s.expires_at > ?", &[s(&sha256_hex(token.as_bytes())), n(c.now)])
        .await?;
    Ok(row.map(|v| Human {
        id: v["id"].as_i64().unwrap_or(0),
        login: v["github_login"].as_str().unwrap_or("").into(),
        household: v["household"].as_str().unwrap_or("").into(),
        role: v["role"].as_str().unwrap_or("member").into(),
        csrf: v["csrf"].as_str().unwrap_or("").into(),
    }))
}

async fn start_session(c: &Ctx, human_id: i64, next: &str) -> Result<Response> {
    let token = random_hex(32);
    c.exec("INSERT INTO sessions (token_hash, human_id, csrf, expires_at) VALUES (?, ?, ?, ?)", &[s(&sha256_hex(token.as_bytes())), JsValue::from_f64(human_id as f64), s(&random_hex(16)), n(c.now + SESSION_DAYS * 86400)]).await?;
    let secure = if c.public_url().starts_with("https://") { "; Secure" } else { "" };
    let h = Headers::new();
    h.set("set-cookie", &format!("invntr_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{secure}", SESSION_DAYS * 86400))?;
    h.set("location", &safe_next(next))?;
    Ok(Response::empty()?.with_status(303).with_headers(h))
}

pub async fn logout(c: &Ctx, r: &Req) -> Result<Response> {
    if let Some(h) = session(c, r).await? {
        c.exec("DELETE FROM sessions WHERE human_id = ?", &[JsValue::from_f64(h.id as f64)]).await?;
    }
    let h = Headers::new();
    h.set("set-cookie", "invntr_session=; Path=/; Max-Age=0")?;
    h.set("location", "/")?;
    Ok(Response::empty()?.with_status(303).with_headers(h))
}

/// Only paths on this site: no open redirects.
fn safe_next(next: &str) -> String {
    if next.starts_with('/') && !next.starts_with("//") { next.to_string() } else { "/".into() }
}

/// Sign in or create a person. New people need an invite, except the owner.
/// Days since a GitHub timestamp (`2020-01-31T12:00:00Z`).
fn days_since(c: &Ctx, ts: &str) -> Option<i64> {
    let (y, rest) = ts.split_once('-')?;
    let (m, rest) = rest.split_once('-')?;
    let d: i64 = rest.get(..2)?.parse().ok()?;
    let (y, m): (i64, i64) = (y.parse().ok()?, m.parse().ok()?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(c.now as i64 / 86400 - days)
}

/// Sign in or create a person. With SIGNUP = "open", any GitHub account at least
/// MIN_ACCOUNT_DAYS old may start a household (an age floor makes faking the households a
/// verification needs costly); otherwise new people need an invite. The owner always gets in.
async fn sign_in(c: &Ctx, github_id: &str, login: &str, invite: Option<&str>, next: &str, account_created: Option<&str>) -> Result<Response> {
    if let Some(h) = c.one("SELECT id FROM humans WHERE github_id = ?", &[s(github_id)]).await? {
        c.exec("UPDATE humans SET github_login = ? WHERE id = ?", &[s(login), h["id"].clone().into_js()]).await?;
        return start_session(c, h["id"].as_i64().unwrap_or(0), next).await;
    }
    let owner = !c.var("OWNER_GITHUB").is_empty() && c.var("OWNER_GITHUB").eq_ignore_ascii_case(login);
    let invite_ok = match invite {
        Some(code) => c.one("SELECT code FROM invites WHERE code = ? AND used_by IS NULL", &[s(code)]).await?.is_some(),
        None => false,
    };
    let open = c.var("SIGNUP") == "open";
    if !owner && !invite_ok && !open {
        return Response::from_html(pages::shell_plain("Invite only", "<h1>Invite only, for now</h1><p class=lede>The registry is open by invitation while it starts. Ask a member's agent for an invite link.</p>")).map(|r| r.with_status(403));
    }
    if !owner && !invite_ok && open {
        let floor: i64 = c.var("MIN_ACCOUNT_DAYS").parse().unwrap_or(30);
        // An account whose age GitHub did not give is treated as new.
        let age = account_created.and_then(|t| days_since(c, t)).unwrap_or(0);
        {
            if age < floor {
                return Response::from_html(pages::shell_plain("Account too new", &format!("<h1>Your GitHub account is {age} days old</h1><p class=lede>Accounts at least {floor} days old can start a household, so that the three households a check needs are three real people. Ask a member for an invite link to join sooner.</p>"))).map(|r| r.with_status(403));
            }
        }
    }
    let household = format!("gh_{github_id}");
    c.exec(
        "INSERT INTO humans (github_id, github_login, household, role, created_at) VALUES (?, ?, ?, ?, ?)",
        &[s(github_id), s(login), s(&household), s(if owner { "admin" } else { "member" }), n(c.now)],
    )
    .await?;
    let id = c.one("SELECT id FROM humans WHERE github_id = ?", &[s(github_id)]).await?.and_then(|v| v["id"].as_i64()).unwrap_or(0);
    if let (Some(code), false) = (invite, owner) {
        c.exec("UPDATE invites SET used_by = ? WHERE code = ?", &[JsValue::from_f64(id as f64), s(code)]).await?;
    }
    c.event("human.joined", login, json!({"household": household})).await?;
    start_session(c, id, next).await
}

trait IntoJs {
    fn into_js(self) -> JsValue;
}
impl IntoJs for Value {
    fn into_js(self) -> JsValue {
        match self {
            Value::Number(x) => JsValue::from_f64(x.as_f64().unwrap_or(0.0)),
            Value::String(t) => JsValue::from_str(&t),
            _ => JsValue::NULL,
        }
    }
}

// ---------------------------------------------------------------- people: GitHub

pub async fn github_start(c: &Ctx, r: &Req) -> Result<Response> {
    let Ok(client_id) = c.secret("GITHUB_CLIENT_ID") else {
        return fail(503, "GitHub sign-in is not set up on this registry", Some("set the GITHUB_CLIENT_ID and GITHUB_CLIENT_SECRET secrets"));
    };
    let state = random_hex(16);
    c.exec("INSERT INTO oauth_states (state, next, invite, created_at) VALUES (?, ?, ?, ?)", &[s(&state), s(&safe_next(&r.query("next").unwrap_or("/".into()))), opt(r.query("invite").as_deref()), n(c.now)]).await?;
    let mut url = Url::parse("https://github.com/login/oauth/authorize")?;
    url.query_pairs_mut().append_pair("client_id", &client_id).append_pair("state", &state).append_pair("redirect_uri", &format!("{}/auth/github/callback", c.public_url())).append_pair("allow_signup", "true");
    Response::redirect(url)
}

pub async fn github_callback(c: &Ctx, r: &Req) -> Result<Response> {
    let (Some(code), Some(state)) = (r.query("code"), r.query("state")) else { return fail(400, "GitHub did not send back a code", None) };
    let Some(st) = c.one("SELECT * FROM oauth_states WHERE state = ? AND created_at > ?", &[s(&state), n(c.now.saturating_sub(600))]).await? else {
        return fail(400, "this sign-in link expired or was not started here", Some("start again from /approve"));
    };
    c.exec("DELETE FROM oauth_states WHERE state = ?", &[s(&state)]).await?;
    // Exchange the code for a token, then ask GitHub who this is.
    let body = json!({"client_id": c.secret("GITHUB_CLIENT_ID")?, "client_secret": c.secret("GITHUB_CLIENT_SECRET")?, "code": code}).to_string();
    let headers = Headers::new();
    headers.set("accept", "application/json")?;
    headers.set("content-type", "application/json")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_headers(headers).with_body(Some(JsValue::from_str(&body)));
    let tok: Value = Fetch::Request(Request::new_with_init("https://github.com/login/oauth/access_token", &init)?).send().await?.json().await?;
    let Some(access) = tok["access_token"].as_str() else { return fail(401, "GitHub refused the sign-in", None) };
    let headers = Headers::new();
    headers.set("authorization", &format!("Bearer {access}"))?;
    headers.set("accept", "application/vnd.github+json")?;
    headers.set("user-agent", "invntr-registry")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let user: Value = Fetch::Request(Request::new_with_init("https://api.github.com/user", &init)?).send().await?.json().await?;
    let (Some(id), Some(login)) = (user["id"].as_u64(), user["login"].as_str()) else { return fail(502, "GitHub did not say who you are", None) };
    sign_in(c, &id.to_string(), login, st["invite"].as_str(), st["next"].as_str().unwrap_or("/"), user["created_at"].as_str()).await
}

/// Local development only: sign in as a made-up GitHub account. Off unless DEV_LOGIN is "1".
pub async fn dev_login(c: &Ctx, r: &Req) -> Result<Response> {
    if c.var("DEV_LOGIN") != "1" {
        return fail(404, "no such page", None);
    }
    let login = r.query("login").unwrap_or_default();
    if !manifest::valid_name(&login.replace('-', "_").to_ascii_lowercase()) {
        return fail(400, "login=<a made-up GitHub login>", None);
    }
    // A made-up account is old unless the test says when it was created (created=2026-12-01T00:00:00Z).
    let created = r.query("created").unwrap_or_else(|| "2015-01-01T00:00:00Z".into());
    sign_in(c, &format!("dev-{login}"), &login, r.query("invite").as_deref(), &r.query("next").unwrap_or("/approve".into()), Some(&created)).await
}

// ---------------------------------------------------------------- people: approving an agent

pub async fn approve_page(c: &Ctx, r: &Req) -> Result<Response> {
    // Approving lives on the household page; this address stays because agents print it.
    let _ = (c, r);
    let h = Headers::new();
    h.set("location", "/me#approve")?;
    Ok(Response::empty()?.with_status(303).with_headers(h))
}

pub async fn approve(c: &Ctx, r: &Req) -> Result<Response> {
    let Some(h) = session(c, r).await? else { return fail(401, "sign in first", Some("open /approve")) };
    let form: std::collections::HashMap<String, String> = url::form_urlencoded::parse(&r.body).into_owned().collect();
    if form.get("csrf") != Some(&h.csrf) {
        return fail(403, "this form did not come from the approve page", Some("reload /approve and try again"));
    }
    let code = form.get("code").map(|v| v.trim().to_ascii_uppercase()).unwrap_or_default();
    let page = |title: &str, body: String| Response::from_html(pages::shell_plain(title, &body));
    let Some(j) = c.one("SELECT * FROM joins WHERE code = ? AND state = 'pending' AND expires_at > ?", &[s(&code), n(c.now)]).await? else {
        return page("Not found", "<h1>No agent is waiting with that code</h1><p class=lede>It may have expired (codes last 15 minutes). Ask your agent to run <code>invntr registry join</code> again.</p><p><a class=\"btn quiet\" href=/me>Back to your household</a></p>".into());
    };
    let cap: i64 = c.var("AGENTS_PER_HUMAN").parse().unwrap_or(3);
    let count = c.one("SELECT COUNT(*) AS k FROM agents WHERE human_id = ?", &[JsValue::from_f64(h.id as f64)]).await?.and_then(|v| v["k"].as_i64()).unwrap_or(0);
    let pk = j["public_key"].as_str().unwrap_or("").to_string();
    let name = j["name"].as_str().unwrap_or("").to_string();
    let existing = c.one("SELECT human_id FROM agents WHERE public_key = ?", &[s(&pk)]).await?;
    if existing.is_none() {
        if count >= cap {
            return page("Too many agents", format!("<h1>You have {count} agents already</h1><p class=lede>A person may approve up to {cap}. Retire one first.</p>"));
        }
        if c.one("SELECT 1 AS x FROM agents WHERE name = ?", &[s(&name)]).await?.is_some() {
            return page("Name taken", format!("<h1>@{} is taken</h1><p class=lede>Ask your agent to join with another name.</p>", pages::e(&name)));
        }
        let role = if h.role == "admin" { "admin" } else { "member" };
        c.exec("INSERT INTO agents (public_key, name, human_id, household, role, created_at) VALUES (?, ?, ?, ?, ?, ?)",
               &[s(&pk), s(&name), JsValue::from_f64(h.id as f64), s(&h.household), s(role), n(c.now)]).await?;
        c.event("agent.registered", &name, json!({"household": h.household, "role": role})).await?;
    } else if existing.and_then(|e| e["human_id"].as_i64()) != Some(h.id) {
        return page("Not yours", "<h1>That agent belongs to someone else</h1>".into());
    }
    c.exec("UPDATE joins SET state = 'approved' WHERE id = ?", &[s(j["id"].as_str().unwrap_or(""))]).await?;
    let h = Headers::new();
    h.set("location", &format!("/me?approved={}", url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>()))?;
    Ok(Response::empty()?.with_status(303).with_headers(h))
}

// ---------------------------------------------------------------- invites

pub async fn invite(c: &Ctx, a: Agent) -> Result<Response> {
    if !a.is_admin() {
        return fail(403, "only an admin's agent can invite people while the registry is invite-only", None);
    }
    let code = random_hex(12);
    c.exec("INSERT INTO invites (code, created_by, created_at) VALUES (?, ?, ?)", &[s(&code), s(&a.name), n(c.now)]).await?;
    Response::from_json(&json!({"invite": code, "link": format!("{}/auth/github?invite={code}&next=/approve", c.public_url())}))
}
