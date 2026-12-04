use std::io::{BufRead, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::budgets::json_text;
use crate::security::{
    AUTH_TIMEOUT, AuthDeadline, ConnectionLimiter, LineRead, MAX_BATCH_STEPS, MAX_CONNECTIONS, MAX_REQUEST_BYTES, read_bounded_line, token_matches,
};
use crate::{AutomationError, Headless, bad};

pub const METHODS: &[&str] = &[
    "ping",
    "methods",
    "session.inspect",
    "command.list",
    "command.run",
    "command.batch",
    "document.open",
    "document.save",
    "mol.import",
    "drawing.import",
    "list.open",
    "list.export",
    "export.svg",
    "export.mol",
    "render",
    "nmr.openFile",
];

fn str_of<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str)
}

fn f64_of(p: &Value, k: &str) -> Result<Option<f64>, AutomationError> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| bad(format!("`{k}` must be a number"))),
    }
}

fn required<'a>(p: &'a Value, k: &str) -> Result<&'a str, AutomationError> {
    str_of(p, k).ok_or_else(|| bad(format!("`{k}` is required")))
}

impl Headless {
    /// Dispatch one request. Unknown methods and bad params are errors, never panics.
    pub fn handle(&mut self, method: &str, p: &Value) -> Result<Value, AutomationError> {
        match method {
            "ping" => Ok(json!("pong")),
            "methods" => Ok(json!(METHODS)),
            "session.inspect" => Ok(self.inspect()),
            "command.list" => Ok(self.command_list(str_of(p, "filter"))),
            "command.run" => self.command_run(required(p, "id")?, p.get("params").cloned().unwrap_or(Value::Null)),
            "command.batch" => {
                let steps = p.get("steps").and_then(Value::as_array).ok_or_else(|| bad("`steps` must be an array of {id, params}"))?;
                if steps.len() > MAX_BATCH_STEPS {
                    return Err(bad(format!("at most {MAX_BATCH_STEPS} steps per batch")));
                }
                Ok(self.batch(steps))
            }
            "document.open" => self.open(required(p, "path")?),
            "document.save" => self.save(str_of(p, "path")),
            "mol.import" => self.import_mol(required(p, "path")?),
            "drawing.import" => self.import_drawing(required(p, "path")?),
            "list.open" => self.open_list(required(p, "path")?),
            "list.export" => {
                let indices = match p.get("indices") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(a)) => Some(
                        a.iter()
                            .map(|v| v.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad("`indices` must be record numbers")))
                            .collect::<Result<Vec<_>, _>>()?,
                    ),
                    Some(_) => return Err(bad("`indices` must be a list of record numbers")),
                };
                self.export_list(required(p, "path")?, indices)
            }
            "export.svg" => self.export_svg(required(p, "path")?, f64_of(p, "pxPerBond")?),
            "export.mol" => self.export_mol(required(p, "path")?),
            "nmr.openFile" => self.nmr_open(required(p, "path")?),
            "render" => {
                let r = self.render(f64_of(p, "pxPerBond")?)?;
                Ok(json!({ "width": r.width, "height": r.height, "png": base64::engine::general_purpose::STANDARD.encode(r.png) }))
            }
            m if m.starts_with("ui.") => Err(bad(format!("`{m}` needs the running app (potioncraft --control <port>); headless renders use `render`"))),
            other => Err(bad(format!("unknown method `{other}` (see `methods`)"))),
        }
    }
}

/// Answer one request line. A panic inside a command becomes an error reply (edits run on a snapshot, so the session stays consistent)
pub fn respond(h: &Mutex<Headless>, line: &str) -> Value {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return json!({"id": null, "ok": false, "error": format!("bad JSON: {e}")}),
    };

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return json!({"id": id, "ok": false, "error": "`method` is required"});
    };

    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h.lock().unwrap_or_else(PoisonError::into_inner).handle(method, &params)))
        .unwrap_or_else(|_| Err(AutomationError::Other(format!("internal error in `{method}`"))));
    match r {
        Ok(v) => json!({"id": id, "ok": true, "result": v}),
        Err(e) => json!({"id": id, "ok": false, "error": e.to_string()}),
    }
}

/// Write one reply line; an oversized reply becomes an error with the same id
fn write_reply(w: &mut impl Write, reply: &Value) -> std::io::Result<()> {
    let text = json_text(reply).unwrap_or_else(|e| json!({"id": reply.get("id"), "ok": false, "error": e.to_string()}).to_string());
    writeln!(w, "{text}")?;
    w.flush()
}

/// Serve JSON lines from `r` to `w` until EOF (stdio mode: no authentication)
pub fn serve_lines(h: &Mutex<Headless>, mut r: impl BufRead, mut w: impl Write) -> std::io::Result<()> {
    let mut line = String::new();
    loop {
        let reply = match read_bounded_line(&mut r, &mut line) {
            Ok(LineRead::Eof) => return Ok(()),
            Ok(LineRead::TooLong) => json!({"id": null, "ok": false, "error": format!("request exceeds {MAX_REQUEST_BYTES} bytes")}),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => json!({"id": null, "ok": false, "error": "request is not UTF-8"}),
            Err(e) => return Err(e),
            Ok(LineRead::Line) if line.trim().is_empty() => continue,
            Ok(LineRead::Line) => respond(h, &line),
        };

        write_reply(&mut w, &reply)?;
    }
}

/// One TCP connection: the first request must be `auth {token}`, as on the app's channel
fn serve_connection(h: &Mutex<Headless>, stream: std::net::TcpStream, token: &str) -> std::io::Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(600)))?;
    let mut r = std::io::BufReader::new(stream.try_clone()?);
    let mut w = stream;
    let mut line = String::new();
    let mut authed = false;
    let mut deadline = Some(AuthDeadline::start(&w, AUTH_TIMEOUT)?);
    loop {
        match read_bounded_line(&mut r, &mut line) {
            Ok(LineRead::Eof) => return Ok(()),
            Ok(LineRead::TooLong) => return write_reply(&mut w, &json!({"id": null, "ok": false, "error": "request too large"})),
            Ok(LineRead::Line) if line.trim().is_empty() => continue,
            Ok(LineRead::Line) => {}
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                write_reply(&mut w, &json!({"id": null, "ok": false, "error": "request is not UTF-8"}))?;
                if !authed {
                    return Ok(());
                }
                continue;
            }
            Err(e) => return Err(e),
        }
        if authed {
            write_reply(&mut w, &respond(h, &line))?;
            continue;
        }
        let req: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let supplied = req.get("params").and_then(|p| p.get("token")).and_then(Value::as_str).unwrap_or_default();
        authed = req.get("method").and_then(Value::as_str) == Some("auth") && token_matches(token, supplied);
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        if !authed {
            return write_reply(&mut w, &json!({"id": id, "ok": false, "error": "authenticate first: {\"method\":\"auth\",\"params\":{\"token\":…}}"}));
        }
        drop(deadline.take());
        write_reply(&mut w, &json!({"id": id, "ok": true}))?;
    }
}

/// Listen on `127.0.0.1:port` (0 picks a port)
pub fn bind_tcp(port: u16) -> Result<TcpListener, AutomationError> {
    TcpListener::bind(("127.0.0.1", port)).map_err(|e| AutomationError::Io(format!("cannot listen on 127.0.0.1:{port}: {e}")))
}

/// Serve authenticated JSON lines on `127.0.0.1:port` (0 picks a port) with one shared session. `ready` gets the bound address
pub fn serve_tcp(port: u16, h: Arc<Mutex<Headless>>, token: String, ready: impl FnOnce(std::net::SocketAddr)) -> Result<(), AutomationError> {
    let listener = bind_tcp(port)?;
    ready(listener.local_addr().map_err(|e| AutomationError::Io(e.to_string()))?);
    serve_listener(listener, h, token)
}

/// Serve authenticated JSON lines on a bound listener (see [`bind_tcp`]) with one shared session
pub fn serve_listener(listener: TcpListener, h: Arc<Mutex<Headless>>, token: String) -> Result<(), AutomationError> {
    let limiter = ConnectionLimiter::default();
    let token = Arc::new(token);
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let Some(permit) = limiter.try_acquire(MAX_CONNECTIONS) else {
            let _ = writeln!(stream, "{}", json!({"id": null, "ok": false, "error": "too many connections"}));
            continue;
        };

        let (h, token) = (h.clone(), token.clone());
        if let Err(e) = std::thread::Builder::new().name("potioncraft-rpc-client".into()).spawn(move || {
            let _permit = permit;
            let _ = serve_connection(&h, stream, &token);
        }) {
            eprintln!("potioncraft: could not start an RPC connection: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::Filesystem;
    use bench_potion_engine::Session;

    fn session() -> Mutex<Headless> {
        Mutex::new(Headless::new(Session::default(), Filesystem::Denied))
    }

    #[test]
    fn lines_round_trip_and_errors() {
        let h = session();
        let input = concat!(
            r#"{"id":1,"method":"command.run","params":{"id":"template.add","params":{"name":"benzene","at":[0,0]}}}"#,
            "\n\n",
            r#"{"id":2,"method":"session.inspect"}"#,
            "\n",
            r#"{"id":3,"method":"nope"}"#,
            "\n",
            "not json\n",
            r#"{"id":4,"method":"command.run","params":{"id":"file.open","params":{"path":"/etc/passwd"}}}"#,
            "\n",
            r#"{"id":5,"method":"document.open","params":{"path":"x.potion"}}"#,
            "\n",
            r#"{"id":6,"method":"command.batch","params":{"steps":[{"id":"edit.selectAll"},{"id":"nope"},{"id":"edit.selectAll"}]}}"#,
            "\n",
        );
        let mut out = Vec::new();
        serve_lines(&h, input.as_bytes(), &mut out).unwrap();
        let r: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(r.len(), 7);
        assert_eq!(r[0]["ok"], true);
        assert_eq!(r[1]["result"]["info"]["formula"], "C6H6");
        assert_eq!(r[2]["ok"], false);
        assert_eq!(r[3]["id"], Value::Null);
        assert!(r[4]["error"].as_str().unwrap().contains("disabled for automation"), "{}", r[4]);
        assert!(r[5]["error"].as_str().unwrap().contains("not granted"), "{}", r[5]);
        assert_eq!(r[6]["result"]["completed"], 1);
        assert_eq!(r[6]["result"]["failed"]["index"], 1);
    }

    #[test]
    fn workspace_files_stay_inside_the_root() {
        let base = std::env::temp_dir().join(format!("pc-rpc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let inside = base.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let ws = crate::AuthorizedWorkspace::new(Some(&inside), Some(&inside)).unwrap();
        let h = Mutex::new(Headless::new(Session::default(), Filesystem::Workspace(ws)));
        let call = |m: &str, p: Value| h.lock().unwrap().handle(m, &p).map_err(|e| e.to_string());
        call("command.run", json!({"id": "draw.chain", "params": {"at": [0, 0], "length": 4}})).unwrap();
        assert_eq!(call("document.save", json!({"path": "chain"})).unwrap()["path"], "chain.potion");
        call("export.svg", json!({"path": "chain.svg"})).unwrap();
        call("export.mol", json!({"path": "chain"})).unwrap();
        assert!(inside.join("chain.potion").is_file() && inside.join("chain.svg").is_file() && inside.join("chain.mol").is_file());
        assert!(call("document.save", json!({"path": "../escape"})).is_err());
        assert!(!base.join("escape.potion").exists());
        let opened = call("document.open", json!({"path": "chain.mol"})).unwrap();
        assert_eq!(opened["info"]["formula"], "C4H10");
        let png = call("render", json!({})).unwrap();
        assert!(png["png"].as_str().unwrap().len() > 100);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn drawings_from_other_editors_through_the_workspace() {
        let base = std::env::temp_dir().join(format!("pc-rpc-drawing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let xml = r#"<CDXML BondLength="10"><page><fragment><n id="1" p="0 0"/><n id="2" p="10 0" Element="8"/><b B="1" E="2"/>
<n id="3" p="20 0" NodeType="GenericNickname"><t><s>R</s></t></n><b B="2" E="3"/></fragment></page></CDXML>"#;
        std::fs::write(base.join("methanol.xml"), xml).unwrap();
        let ws = crate::AuthorizedWorkspace::new(Some(&base), Some(&base)).unwrap();
        let h = Mutex::new(Headless::new(Session::default(), Filesystem::Workspace(ws)));
        let call = |m: &str, p: Value| h.lock().unwrap().handle(m, &p).map_err(|e| e.to_string());
        let opened = call("document.open", json!({"path": "methanol.xml"})).unwrap();
        assert_eq!(opened["info"]["formula"], "CH4O");
        assert!(!opened["leftOut"].as_array().unwrap().is_empty(), "{opened}");
        let added = call("drawing.import", json!({"path": "methanol.xml"})).unwrap();
        assert_eq!(added["atoms"].as_array().unwrap().len(), 2);
        assert!(call("drawing.import", json!({"path": "../outside.xml"})).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn structure_lists_through_the_workspace() {
        let base = std::env::temp_dir().join(format!("pc-rpc-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let rec = |name: &str, el: &str| {
            format!(
                "{name}\n\n\n  2  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0\n    1.5000    0.0000    0.0000 {el:<3} 0  0  0  0  0  0  0  0  0  0  0  0\n  1  2  1  0  0  0  0\nM  END\n> <ID>\n{name}\n\n$$$$\n"
            )
        };
        std::fs::write(base.join("two.sdf"), rec("methanol", "O") + &rec("methylamine", "N")).unwrap();
        let ws = crate::AuthorizedWorkspace::new(Some(&base), Some(&base)).unwrap();
        let h = Mutex::new(Headless::new(Session::default(), Filesystem::Workspace(ws)));
        let call = |m: &str, p: Value| h.lock().unwrap().handle(m, &p).map_err(|e| e.to_string());
        let opened = call("list.open", json!({"path": "two.sdf"})).unwrap();
        assert_eq!(opened["list"]["count"], 2);
        call("command.run", json!({"id": "list.select", "params": {"index": 1}})).unwrap();
        assert_eq!(call("session.inspect", json!({})).unwrap()["info"]["formula"], "CH5N");
        let out = call("list.export", json!({"path": "copy.sdf", "indices": [1]})).unwrap();
        assert_eq!(out["records"], 1);
        assert!(std::fs::read_to_string(base.join("copy.sdf")).unwrap().contains("methylamine"));
        assert!(call("list.export", json!({"path": "../escape.sdf"})).is_err());
        // Opening through document.open reports the list too.
        assert_eq!(call("document.open", json!({"path": "two.sdf"})).unwrap()["list"]["count"], 2);
        std::fs::remove_dir_all(base).unwrap();
    }
}
