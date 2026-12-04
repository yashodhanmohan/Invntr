use super::{Backend, parameter::*};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock as Content};
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::budgets::{MAX_PNG_SIDE, fit_png, json_text};
use crate::headless::batch_reply;
use crate::run_log::{RUN_LOGGED, RunLog};
use crate::security::MAX_BATCH_STEPS;
use crate::workspace::authorize_command;
use crate::{AutomationError, BridgeClient, Headless, bad};

#[derive(Clone)]
pub struct LifeCraftMcp {
    backend: Arc<Backend>,
    /// Bridge mode's run log (a headless backend logs in [`Headless::command_run`])
    log: Option<Arc<RunLog>>,
    tool_router: ToolRouter<Self>,
}

fn ok_json(v: &Value) -> CallToolResult {
    match json_text(v) {
        Ok(text) => CallToolResult::success(vec![Content::text(text)]),
        Err(e) => fail(e),
    }
}

fn fail(e: impl std::fmt::Display) -> CallToolResult {
    CallToolResult::error(vec![Content::text(e.to_string())])
}

fn to_result(r: Result<Value, AutomationError>) -> Result<CallToolResult, McpError> {
    Ok(match r {
        Ok(v) => ok_json(&v),
        Err(e) => fail(e),
    })
}

/// A `{width, height, png: base64}` app screenshot reply as image content
fn image_result(r: Result<Value, AutomationError>, note: &str) -> Result<CallToolResult, McpError> {
    let png = r.and_then(|v| {
        let b64 = v.get("png").and_then(Value::as_str).ok_or_else(|| AutomationError::Other("the reply has no PNG".into()))?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| AutomationError::Other(format!("bad PNG data: {e}")))?;
        Ok(base64::engine::general_purpose::STANDARD.encode(fit_png(bytes, MAX_PNG_SIDE)?))
    });
    Ok(match png {
        Ok(b64) => CallToolResult::success(vec![Content::image(b64, "image/png"), Content::text(note.to_string())]),
        Err(e) => fail(e),
    })
}

fn params<T: Serialize>(p: &T) -> Value {
    serde_json::to_value(p).unwrap_or(Value::Null)
}

impl LifeCraftMcp {
    pub fn headless(h: Headless) -> Self {
        Self::with_backend(Backend::Headless(Arc::new(Mutex::new(h))))
    }

    pub fn bridge(client: BridgeClient) -> Self {
        Self::with_backend(Backend::Bridge(Arc::new(client)))
    }

    pub fn with_backend(backend: Backend) -> Self {
        LifeCraftMcp { backend: Arc::new(backend), log: None, tool_router: Self::tool_router() }
    }

    /// Bridge mode: log the commands this server sends to the app, and tell the app it need not
    /// log them again. A headless server logs through its [`Headless`] instead
    pub fn with_run_log(mut self, log: Option<RunLog>) -> Self {
        self.log = log.map(Arc::new);
        self
    }

    /// Serve MCP on stdin/stdout until the client disconnects
    pub async fn serve_stdio(self) -> Result<(), AutomationError> {
        let running = self.serve(rmcp::transport::stdio()).await.map_err(|e| AutomationError::Other(format!("MCP start: {e}")))?;
        running.waiting().await.map_err(|e| AutomationError::Other(e.to_string()))?;
        Ok(())
    }

    fn is_bridge(&self) -> bool {
        matches!(*self.backend, Backend::Bridge(_))
    }

    /// One control-channel method on the backend
    async fn call(&self, method: &str, p: Value) -> Result<Value, AutomationError> {
        match &*self.backend {
            Backend::Headless(h) => {
                let (h, m) = (h.clone(), method.to_string());
                // Commands never panic (the engine's `panic_hunt`) and a refused edit leaves its document as it was (`Session::edit`). Should a panic slip through mid-edit the document may be half-changed, but the server keeps serving after the poisoned lock
                tokio::task::spawn_blocking(move || h.lock().unwrap_or_else(PoisonError::into_inner).handle(&m, &p))
                    .await
                    .unwrap_or_else(|_| Err(AutomationError::Other(format!("internal error in `{method}`"))))
            }
            Backend::Bridge(b) => match method {
                "command.run" => {
                    let id = p.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                    let params = p.get("params").cloned().unwrap_or(Value::Null);
                    let Some(log) = &self.log else {
                        authorize_command(&id, &params)?;
                        return b.call(method, p).await;
                    };
                    let mut p = p;
                    if let Some(o) = p.as_object_mut() {
                        // the app's control channel skips the commands its caller logs (one line each)
                        o.insert(RUN_LOGGED.into(), json!(true));
                    }
                    let r = match authorize_command(&id, &params) {
                        Ok(()) => b.call(method, p).await,
                        Err(e) => Err(e),
                    };
                    match &r {
                        Ok(v) => log.record(&id, &params, Ok(v), Vec::new()),
                        Err(e) => log.record(&id, &params, Err(&e.to_string()), Vec::new()),
                    }
                    r
                }
                "command.batch" => Err(bad("`command.batch` runs step by step in bridge mode")),
                _ => b.call(method, p).await,
            },
        }
    }

    async fn bridge_only(&self, method: &str, p: Value) -> Result<Value, AutomationError> {
        if self.is_bridge() {
            self.call(method, p).await
        } else {
            Err(bad(format!("`{method}` needs the running app: start `lifecraft --control <port>` and run `lifecraft-cli mcp --bridge <port>`")))
        }
    }
}

// --------------------------------------------------------------------------------------------- Tools

#[tool_router]
impl LifeCraftMcp {
    #[tool(description = "The whole session as JSON: every open document (id, name, length, topology, feature count, save path, dirty, \
        selection, undo depth), which one is active, and the log of what happened. Use it to see what you changed.")]
    async fn session_inspect(&self) -> Result<CallToolResult, McpError> {
        to_result(self.call("session.inspect", json!({})).await)
    }

    #[tool(description = "Open a sequence file below the read root (GenBank, FASTA, SnapGene .dna) and make it the active document. \
        Returns {docs: [id], notices}; notices say what the file held that LifeCraft does not keep. Paths outside the read root are refused.")]
    async fn document_open(&self, Parameters(p): Parameters<OpenParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("command.run", json!({"id": "file.open", "params": {"path": p.path}})).await)
    }

    #[tool(description = "Save the active document below the write root. With `path` (and optional `format`: genbank or fasta) it is \
        file.save_as; without, it is file.save to the document's own path. Returns {path, format, notices}. Paths outside the write root \
        are refused.")]
    async fn document_save(&self, Parameters(p): Parameters<SaveParams>) -> Result<CallToolResult, McpError> {
        let r = match (p.path, p.format) {
            (Some(path), format) => self.call("command.run", json!({"id": "file.save_as", "params": {"path": path, "format": format}})).await,
            (None, None) => self.call("command.run", json!({"id": "file.save"})).await,
            (None, Some(_)) => Err(bad("`format` needs a `path`: plain save keeps the document's format")),
        };
        to_result(r)
    }

    #[tool(description = "List engine commands: id, label, menu path, shortcut, params doc and whether it can run now.")]
    async fn command_list(&self, Parameters(p): Parameters<FilterParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("command.list", params(&p)).await)
    }

    #[tool(description = "Run an engine command by id with JSON params (see command_list). Runs with defaults, never opens a \
        dialog. Positions are 1-based and inclusive. Commands given host paths are disabled: open and save with document_open and \
        document_save.")]
    async fn command_run(&self, Parameters(p): Parameters<RunParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("command.run", params(&p)).await)
    }

    #[tool(description = "Run several commands in order: steps [{id, params}]. Stops at the first error. Returns {completed, \
        results, failed: {index, id, error} | null}; a failed batch is a tool error.")]
    async fn command_batch(&self, Parameters(p): Parameters<BatchParams>) -> Result<CallToolResult, McpError> {
        if p.steps.len() > MAX_BATCH_STEPS {
            return Ok(fail(format!("at most {MAX_BATCH_STEPS} steps per batch")));
        }
        let reply = if self.is_bridge() {
            let mut results = Vec::new();
            let mut failed = None;
            for (i, s) in p.steps.iter().enumerate() {
                match self.call("command.run", params(s)).await {
                    Ok(v) => results.push(v),
                    Err(e) => {
                        failed = Some((i, s.id.as_str(), e.to_string()));
                        break;
                    }
                }
            }
            batch_reply(results, failed)
        } else {
            match self.call("command.batch", params(&p)).await {
                Ok(v) => v,
                Err(e) => return Ok(fail(e)),
            }
        };
        Ok(if reply["failed"].is_null() { ok_json(&reply) } else { fail(json_text(&reply).unwrap_or_else(|e| e.to_string())) })
    }

    #[tool(description = "Bridge mode: PNG of the whole app window (downscaled to 2048 px a side at most).")]
    async fn ui_screenshot(&self) -> Result<CallToolResult, McpError> {
        image_result(self.bridge_only("ui.screenshot", json!({})).await, "screenshot of the app window")
    }

    #[tool(description = "Bridge mode: the app's UI state (panels, windows, preferences, toasts).")]
    async fn ui_inspect(&self) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.inspect", json!({})).await)
    }

    #[tool(description = "Bridge mode: activate a menu item by id like a click (may open a window). ui.menu.list lists ids.")]
    async fn ui_menu_invoke(&self, Parameters(p): Parameters<MenuParams>) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.menu.invoke", params(&p)).await)
    }

    #[tool(description = "Bridge mode: synthesize mouse, keyboard and text input in the app window (clicks, drags, \
        scrolling, shortcuts, typing). Positions are window points.")]
    async fn ui_input(&self, Parameters(p): Parameters<InputParams>) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.input", params(&p)).await)
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "lifecraft",
    instructions = "LifeCraft, a desktop app for biology labs; its first module edits DNA sequences. Open a file with \
        document_open, then every action is an engine command: list them with command_list and run them with command_run or \
        command_batch (positions are 1-based and inclusive); save with document_save; check the session with session_inspect. With the \
        running app (bridge mode) ui_screenshot, ui_inspect, ui_menu_invoke and ui_input drive the window."
)]
impl ServerHandler for LifeCraftMcp {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::Filesystem;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_panic_does_not_wedge_the_session() {
        let mcp = LifeCraftMcp::headless(Headless::new(bench_life_engine::Session::new(), Filesystem::Denied));
        let Backend::Headless(h) = &*mcp.backend else { panic!("headless") };
        let h2 = h.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _g = h2.lock().unwrap();
            panic!("boom")
        })
        .await;
        assert!(mcp.call("session.inspect", json!({})).await.is_ok());
    }

    #[test]
    fn the_server_offers_the_generic_document_and_ui_tools() {
        let mut names: Vec<String> = LifeCraftMcp::tool_router().list_all().into_iter().map(|t| t.name.to_string()).collect();
        names.sort();
        let want = [
            "command_batch",
            "command_list",
            "command_run",
            "document_open",
            "document_save",
            "session_inspect",
            "ui_input",
            "ui_inspect",
            "ui_menu_invoke",
            "ui_screenshot",
        ];
        assert_eq!(names, want);
    }

    #[test]
    fn oversized_replies_become_errors() {
        let r = ok_json(&json!("x".repeat(crate::budgets::MAX_RESPONSE_BYTES)));
        assert_eq!(r.is_error, Some(true));
    }
}
