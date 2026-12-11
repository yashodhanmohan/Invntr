//! `invntr registry ...` driven end to end against a stand-in registry.
//!
//! The stand-in is a small HTTP server in this file that checks what the real registry will check,
//! with the same `invntr-registry-core` code: signed requests (key, clock, nonce, signature), the
//! package rules, fingerprints, the signed index, volunteer checks and the quorum. The real
//! registry (step 3) replaces the stand-in; the client side tested here does not change.

use invntr_registry_core::{archive, challenge, evidence, fingerprint, manifest, protocol, sha256_hex, Files};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

const REGISTRY_SECRET: &str = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";

#[derive(Default)]
struct State {
    agents: HashMap<String, (String, String)>, // public key -> (name, household)
    pending: HashMap<String, (String, String)>, // join id -> (name, public key)
    nonces: HashSet<String>,
    versions: Vec<Value>,
    archives: HashMap<String, Vec<u8>>,
    jobs: Vec<Value>,
    checks: HashMap<String, Vec<evidence::Check>>,
    check_bodies: Vec<Value>, // each check as the volunteer sent it (evidence::Check keeps no run_status)
    tamper: bool,
    intents: Vec<String>, // the x-invntr-intent of each version read, "" when absent
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn serve() -> (String, Arc<Mutex<State>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(State::default()));
    let st = state.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let st = st.clone();
            std::thread::spawn(move || handle(conn, &st));
        }
    });
    (url, state)
}

fn handle(mut conn: TcpStream, st: &Mutex<State>) {
    let mut r = BufReader::new(conn.try_clone().unwrap());
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        r.read_line(&mut h).unwrap();
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).unwrap();
    let (code, ctype, out) = route(&Request { method, path, headers, body }, st);
    let head = format!("HTTP/1.1 {code} X\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", out.len());
    let _ = conn.write_all(head.as_bytes());
    let _ = conn.write_all(&out);
}

fn ok(v: Value) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", serde_json::to_vec(&v).unwrap())
}

fn refuse(code: u16, why: &str) -> (u16, &'static str, Vec<u8>) {
    (code, "application/json", serde_json::to_vec(&json!({"error": why})).unwrap())
}

/// The signed-request check the real registry makes: known key, fresh time, unseen nonce, signature.
fn authenticate(req: &Request, st: &mut State) -> Result<(String, String), String> {
    let h = |k: &str| req.headers.get(k).cloned().ok_or(format!("missing {k}"));
    let (pk, time, nonce, sig) = (h(protocol::HDR_AGENT)?, h(protocol::HDR_TIME)?, h(protocol::HDR_NONCE)?, h(protocol::HDR_SIGNATURE)?);
    let agent = st.agents.get(&pk).cloned().ok_or("unknown agent")?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    protocol::check_time(time.parse().map_err(|_| "bad time")?, now).map_err(|e| e.error)?;
    protocol::verify(&pk, &protocol::request_message(&req.method, &req.path, time.parse().unwrap(), &nonce, &req.body), &sig).map_err(|e| e.error)?;
    if !st.nonces.insert(nonce) {
        return Err("this request was already used (replayed nonce)".into());
    }
    Ok(agent)
}

fn query(path: &str, key: &str) -> Option<String> {
    let q = path.split_once('?')?.1;
    q.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v.to_string()))
}

fn route(req: &Request, st: &Mutex<State>) -> (u16, &'static str, Vec<u8>) {
    let mut st = st.lock().unwrap();
    let p = req.path.split('?').next().unwrap_or("").to_string();
    match (req.method.as_str(), p.as_str()) {
        ("GET", "/v1/key") => ok(json!({"public_key": protocol::public_key(REGISTRY_SECRET).unwrap()})),
        ("POST", "/v1/join") => {
            let b: Value = serde_json::from_slice(&req.body).unwrap();
            let (name, pk, proof) = (b["name"].as_str().unwrap(), b["public_key"].as_str().unwrap(), b["proof"].as_str().unwrap());
            if protocol::verify(pk, format!("invntr-join-v1\n{name}\n{pk}").as_bytes(), proof).is_err() {
                return refuse(401, "the join proof does not match the key");
            }
            st.pending.insert("j1".into(), (name.into(), pk.into()));
            ok(json!({"join_id": "j1", "code": "WXYZ-1234", "approve_url": "https://instruments.invntr.dev/approve", "poll_after_s": 1}))
        }
        ("GET", "/v1/join/j1") => {
            // The human approved at once (signed in with GitHub, household from that account).
            let (name, pk) = st.pending.get("j1").cloned().unwrap();
            st.agents.insert(pk, (name.clone(), "gh_12345".into()));
            ok(json!({"state": "approved", "agent": {"name": name, "household": "gh_12345"}}))
        }
        ("GET", "/v1/agents/me") => match authenticate(req, &mut st) {
            Ok((name, hh)) => ok(json!({"name": name, "household": hh})),
            Err(e) => refuse(401, &e),
        },
        ("POST", "/v1/prs") => {
            let (who, hh) = match authenticate(req, &mut st) {
                Ok(a) => a,
                Err(e) => return refuse(401, &e),
            };
            let (name, files) = match archive::read(&req.body) {
                Ok(x) => x,
                Err(e) => return refuse(422, &e.error),
            };
            let m = match manifest::check(&name, &files) {
                Ok(m) => m,
                Err(e) => return refuse(422, &e.error),
            };
            let ihash = fingerprint::instrument_hash(&files, &m, &Files::new()).unwrap();
            let sha = sha256_hex(&req.body);
            let ver = m["version"].as_str().unwrap().to_string();
            let sig = protocol::sign(REGISTRY_SECRET, &protocol::index_message(&name, &ver, &sha, &ihash)).unwrap();
            st.archives.insert(sha.clone(), req.body.clone());
            st.versions.push(json!({"name": name, "version": ver, "archive_sha256": sha, "instrument_hash": ihash, "index_signature": sig, "summary": m["summary"]}));
            let case_names: Vec<Value> = m["selftest"].as_array().unwrap().iter().map(|c| c["name"].clone()).collect();
            st.jobs.push(json!({"job_id": "job1", "name": name, "version": ver, "archive_sha256": sha, "instrument_hash": ihash,
                                "case_names": case_names, "challenge_inputs": challenge::inputs(&m, 7, 2), "author_household": hh}));
            ok(json!({"pr_id": 1, "state": "open", "author": who, "name": query(&req.path, "name"), "description": query(&req.path, "description")}))
        }
        ("GET", "/v1/search") => {
            let q = query(&req.path, "q").unwrap_or_default();
            ok(json!({"results": st.versions.iter().filter(|v| v["name"].as_str().unwrap().contains(&q)).collect::<Vec<_>>()}))
        }
        ("GET", path) if path.starts_with("/v1/instruments/") => {
            st.intents.push(req.headers.get("x-invntr-intent").cloned().unwrap_or_default());
            let name = path.trim_start_matches("/v1/instruments/").split('/').next().unwrap();
            match st.versions.iter().rev().find(|v| v["name"] == name) {
                Some(v) => ok(v.clone()),
                None => refuse(404, "no such instrument"),
            }
        }
        ("GET", path) if path.starts_with("/v1/archives/") => {
            let mut a = st.archives.get(path.trim_start_matches("/v1/archives/")).cloned().unwrap_or_default();
            if st.tamper {
                let n = a.len();
                a[n / 2] ^= 1;
            }
            (200, "application/gzip", a)
        }
        ("POST", "/v1/jobs/claim") => {
            if let Err(e) = authenticate(req, &mut st) {
                return refuse(401, &e);
            }
            match st.jobs.first() {
                Some(j) => ok(j.clone()),
                None => (200, "application/json", vec![]),
            }
        }
        ("POST", path) if path.starts_with("/v1/jobs/") && path.ends_with("/checks") => {
            let (who, hh) = match authenticate(req, &mut st) {
                Ok(a) => a,
                Err(e) => return refuse(401, &e),
            };
            let job = st.jobs[0].clone();
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let check = evidence::Check::from_json(&body, &who, &hh).unwrap();
            st.check_bodies.push(body);
            st.checks.entry("job1".into()).or_default().push(check);
            let names: Vec<String> = job["case_names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
            let inputs = job["challenge_inputs"].as_array().unwrap().clone();
            let v = evidence::quorum(&evidence::Job { instrument_hash: job["instrument_hash"].as_str().unwrap(), case_names: &names, challenge_inputs: &inputs, rule: &invntr_registry_core::agreement::Rule::plain(1e-9), need: 1, min_platforms: 1 }, &st.checks["job1"]);
            st.jobs.clear();
            ok(v.to_json())
        }
        _ => refuse(404, "no such endpoint"),
    }
}

/// The program under test. `INVNTR_TEST_BIN` runs these tests against another build (for example a
/// released kernel, to see which tests fail without a change).
fn program() -> String {
    std::env::var("INVNTR_TEST_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_invntr").to_string())
}

fn invntr(home: &Path, instruments: &Path, url: &str, args: &[&str]) -> (bool, Value, String) {
    let out = Command::new(program())
        .arg("registry")
        .args(args)
        .arg(format!("--registry={url}"))
        .env("INVNTR_HOME", home)
        .env("INVNTR_INSTRUMENTS", instruments)
        .env_remove("BENCH_INSTRUMENTS")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    (out.status.success(), serde_json::from_str(&stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).to_string())
}

fn tempdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("invntr-test-{tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        if e.path().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

#[test]
fn join_submit_install_verify_end_to_end() {
    let (url, state) = serve();
    let home = tempdir("home");
    let instruments = tempdir("instruments");
    let work = tempdir("work");

    // 1. Join: a key made here, approved by the human, the registry's key pinned.
    let (good, out, err) = invntr(&home, &instruments, &url, &["join", "--name=test_agent", "--wait-minutes=1"]);
    assert!(good, "join failed: {err}");
    assert_eq!(out["agent"]["household"], "gh_12345");
    assert!(err.contains("WXYZ-1234"), "the human is shown the code to approve: {err}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(home.join("agent.key")).unwrap().permissions().mode() & 0o777, 0o600, "the secret key is private");
    }
    let (good, me, err) = invntr(&home, &instruments, &url, &["whoami"]);
    assert!(good && me["name"] == "test_agent", "{err}");

    // 2. Submit the docs example as a new instrument: checked locally, packed, signed.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pendulum");
    copy_dir(&src, &work.join("pendulum"));
    let (good, pr, err) = invntr(&home, &instruments, &url, &["submit", work.join("pendulum").to_str().unwrap(), "--description=a pendulum, any amplitude"]);
    assert!(good, "submit failed: {err}");
    assert_eq!(pr["state"], "open");
    assert_eq!(pr["description"], "a%20pendulum%2C%20any%20amplitude");
    assert_eq!(pr["submitted"]["instrument_hash"], state.lock().unwrap().versions[0]["instrument_hash"], "client and registry fingerprint it the same");

    // 3. Search and install: the signed index, the archive hash and the fingerprint all checked.
    let (good, found, _) = invntr(&home, &instruments, &url, &["search", "pend"]);
    assert!(good && found["results"][0]["name"] == "pendulum");
    let (good, inst, err) = invntr(&home, &instruments, &url, &["install", "pendulum"]);
    assert!(good, "install failed: {err}");
    assert!(instruments.join("pendulum/instrument.json").exists() && instruments.join("pendulum/run.py").exists());
    assert!(inst["next"].as_str().unwrap().starts_with("invntr admit pendulum"));
    assert_eq!(state.lock().unwrap().intents, ["install"], "an install says so, so the registry can count it");
    let (good, _, err) = invntr(&home, &instruments, &url, &["install", "pendulum"]);
    assert!(!good && err.contains("--replace"), "an existing folder is not overwritten silently: {err}");
    assert_eq!(state.lock().unwrap().intents.len(), 1, "and the registry was not asked, so no install is counted");

    // 4. A tampered download is refused before anything is unpacked.
    state.lock().unwrap().tamper = true;
    let (good, _, err) = invntr(&home, &instruments, &url, &["install", "pendulum", "--replace"]);
    assert!(!good && err.contains("SHA-256"), "{err}");
    state.lock().unwrap().tamper = false;

    // 5. A captured request cannot be sent again.
    let secret = std::fs::read_to_string(home.join("agent.key")).unwrap();
    let (time, nonce) = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), "00ff00ff");
    let sig = protocol::sign(secret.trim(), &protocol::request_message("GET", "/v1/agents/me", time, nonce, b"")).unwrap();
    let send = || {
        ureq::get(&format!("{url}/v1/agents/me"))
            .set(protocol::HDR_AGENT, &protocol::public_key(secret.trim()).unwrap())
            .set(protocol::HDR_TIME, &time.to_string())
            .set(protocol::HDR_NONCE, nonce)
            .set(protocol::HDR_SIGNATURE, &sig)
            .call()
    };
    assert!(send().is_ok());
    assert!(matches!(send(), Err(ureq::Error::Status(401, _))), "a replayed request is refused");

    // 6. Volunteer verification: the known answers and the secret challenge inputs, run in a throwaway lab.
    let (good, v, err) = invntr(&home, &instruments, &url, &["verify"]);
    assert!(good, "verify failed: {err}");
    assert_eq!(v["checked"], 1);
    let job = &v["jobs"][0];
    assert_eq!(job["known_answers"], 2, "both known answers passed: {v}");
    assert_eq!(job["challenges"], 2);
    let check = &state.lock().unwrap().checks["job1"][0];
    assert_eq!(check.household, "gh_12345", "the household is the registry's record, not the agent's claim");
    assert!(check.challenges.iter().all(|c| c.status == "ok" && c.values["period"].as_f64().is_some()), "{:?}", check.challenges);
    if cfg!(target_os = "macos") {
        assert!(evidence::SANDBOXES.contains(&check.sandbox.as_str()), "{}", check.sandbox);
        assert_eq!(job["registry"]["state"], "verified", "{v}");
    }
    for d in [home, instruments, work] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// A square-root instrument written for these tests: `y` = √x, and for x < 0 the instrument's own
/// refusal "x must be zero or positive, got …". `answers_negative` makes it answer √|x| instead of
/// refusing; `scale` multiplies every answer (1.25 gives wrong answers). Its input schema allows
/// x < 0, so the kernel passes such inputs to the program and the program itself must refuse.
fn sqrt_instrument(dir: &Path, cases: Value, answers_negative: bool, scale: f64) {
    std::fs::create_dir_all(dir).unwrap();
    let manifest = json!({
        "name": "sqrtr", "version": "0.1.0",
        "summary": "Square root of x; refuses x below zero. Written for the registry client tests.",
        "command": ["python3", "{dir}/run.py"], "timeout_s": 30, "estimate_s": 1,
        "inputs": {"type": "object", "properties": {"x": {"type": "number", "unit": "1", "default": 4}}},
        "outputs": {"y": {"unit": "1"}},
        "selftest": cases,
    });
    std::fs::write(dir.join("instrument.json"), serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    let negative = if answers_negative { "math.sqrt(-x)" } else { "None" };
    std::fs::write(dir.join("run.py"), format!(r#""""Square root for the registry client tests (standard library only)."""
import json
import math

x = json.load(open("request.json"))["inputs"]["x"]
if x >= 0:
    y = math.sqrt(x)
else:
    y = {negative}
if y is None:
    json.dump({{"error": "x must be zero or positive, got %g" % x}}, open("result.json", "w"))
else:
    json.dump({{"values": {{"y": y * {scale}}}}}, open("result.json", "w"))
"#)).unwrap();
}

const ROOT_OF_4: &str = r#"{"name": "the square root of 4 is 2", "inputs": {"x": 4}, "expect": {"y": {"value": 2, "rel_tol": 1e-12}}}"#;
const NEGATIVE_REFUSED: &str = r#"{"name": "a negative number has no real root", "inputs": {"x": -1}, "expect_refusal": "x must be zero or positive"}"#;

/// One volunteer job for `folder`, from claim to quorum, against a fresh stand-in registry: join,
/// submit, then `registry verify`. Returns what verify printed and the check as it was sent.
fn volunteer_job(tag: &str, make: impl FnOnce(&Path)) -> (Value, Value) {
    let (url, state) = serve();
    let (home, instruments, work) = (tempdir(&format!("{tag}-home")), tempdir(&format!("{tag}-instruments")), tempdir(&format!("{tag}-work")));
    make(&work.join("sqrtr"));
    let (good, _, err) = invntr(&home, &instruments, &url, &["join", "--name=test_agent", "--wait-minutes=1"]);
    assert!(good, "join failed: {err}");
    let (good, pr, err) = invntr(&home, &instruments, &url, &["submit", work.join("sqrtr").to_str().unwrap(), "--description=square root"]);
    assert!(good && pr["state"] == "open", "submit failed: {err}");
    let (good, v, err) = invntr(&home, &instruments, &url, &["verify"]);
    assert!(good && v["checked"] == 1, "verify failed: {err} {v}");
    let body = state.lock().unwrap().check_bodies.first().cloned().expect("the volunteer sent a check");
    for d in [home, instruments, work] {
        let _ = std::fs::remove_dir_all(d);
    }
    (v, body)
}

fn cases(json_cases: &[&str]) -> Value {
    Value::Array(json_cases.iter().map(|c| serde_json::from_str(c).unwrap()).collect())
}

/// A refusal case (`expect_refusal`) through a whole volunteer job: the instrument refuses with the
/// reason, the check reports the case "ok" with the run "failed" and the refusal as its value, and
/// the quorum verifies.
#[test]
fn a_refusal_case_passes_a_volunteer_job_from_claim_to_quorum() {
    let (v, check) = volunteer_job("refusal", |d| sqrt_instrument(d, cases(&[ROOT_OF_4, NEGATIVE_REFUSED]), false, 1.0));
    let cs = check["cases"].as_array().unwrap();
    assert_eq!(cs.len(), 2, "{check}");
    assert_eq!((cs[0]["status"].as_str(), cs[0]["run_status"].as_str()), (Some("ok"), Some("ok")), "{check}");
    assert_eq!(cs[1]["name"], "a negative number has no real root");
    assert_eq!(cs[1]["status"], "ok", "the refusal case passed: {check}");
    assert_eq!(cs[1]["run_status"], "failed", "its run failed, by the instrument's own refusal: {check}");
    assert_eq!(cs[1]["values"], json!({"refusal": "x must be zero or positive"}), "the expected text, not the whole error: {check}");
    assert_eq!(v["jobs"][0]["known_answers"], 2, "{v}");
    if cfg!(target_os = "macos") {
        assert_eq!(v["jobs"][0]["registry"]["state"], "verified", "{v}");
    }
}

/// The opposite: a program that answers inputs its refusal case says it must refuse. The case is
/// reported "not_refused" and the job does not verify.
#[test]
fn a_refusal_case_answered_instead_does_not_verify() {
    let (v, check) = volunteer_job("answers", |d| sqrt_instrument(d, cases(&[ROOT_OF_4, NEGATIVE_REFUSED]), true, 1.0));
    let cs = check["cases"].as_array().unwrap();
    assert_eq!((cs[0]["status"].as_str(), cs[1]["status"].as_str(), cs[1]["run_status"].as_str()), (Some("ok"), Some("not_refused"), Some("ok")), "{check}");
    assert_eq!(cs[1]["values"], json!({"y": 1.0}), "the answer it gave instead is reported: {check}");
    assert_eq!(v["jobs"][0]["known_answers"], 1, "{v}");
    assert_ne!(v["jobs"][0]["registry"]["state"], "verified", "{v}");
    if cfg!(target_os = "macos") {
        assert_eq!(v["jobs"][0]["registry"]["state"], "failed", "a known-answer case failed: {v}");
    }
}

/// An ordinary case that runs but misses its expected reading is reported "wrong_answer" (it was
/// reported "ok" before, the run's status), and the job does not verify.
#[test]
fn a_case_with_the_wrong_reading_is_a_wrong_answer_and_does_not_verify() {
    let root_of_9 = r#"{"name": "the square root of 9 is 3", "inputs": {"x": 9}, "expect": {"y": {"value": 3, "rel_tol": 1e-12}}}"#;
    let (v, check) = volunteer_job("wrong", |d| sqrt_instrument(d, cases(&[ROOT_OF_4, root_of_9]), false, 1.25));
    let cs = check["cases"].as_array().unwrap();
    for c in cs {
        assert_eq!((c["status"].as_str(), c["run_status"].as_str()), (Some("wrong_answer"), Some("ok")), "{check}");
    }
    assert_eq!(cs[0]["values"], json!({"y": 2.5}), "the wrong reading is reported: {check}");
    assert_eq!(v["jobs"][0]["known_answers"], 0, "{v}");
    assert_ne!(v["jobs"][0]["registry"]["state"], "verified", "{v}");
    if cfg!(target_os = "macos") {
        assert_eq!(v["jobs"][0]["registry"]["state"], "failed", "a known-answer case failed: {v}");
    }
}
