use super::{Backend, parameter::*};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock as Content};
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::budgets::{MAX_PNG_SIDE, check_png, fit_png, json_text};
use crate::headless::batch_reply;
use crate::security::MAX_BATCH_STEPS;
use crate::workspace::authorize_command;
use crate::{AutomationError, BridgeClient, Headless, bad};

#[derive(Clone)]
pub struct PotionCraftMcp {
    backend: Arc<Backend>,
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

/// A `{width, height, png: base64}` reply (render or app screenshot) as image content
fn image_result(r: Result<Value, AutomationError>, note: &str, refit: bool) -> Result<CallToolResult, McpError> {
    let png = r.and_then(|v| {
        let b64 = v.get("png").and_then(Value::as_str).ok_or_else(|| AutomationError::Other("the reply has no PNG".into()))?;
        if !refit {
            check_png(b64.len() / 4 * 3)?;
            return Ok(b64.to_string());
        }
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

impl PotionCraftMcp {
    pub fn headless(h: Headless) -> Self {
        Self::with_backend(Backend::Headless(Arc::new(Mutex::new(h))))
    }

    pub fn bridge(client: BridgeClient) -> Self {
        Self::with_backend(Backend::Bridge(Arc::new(client)))
    }

    pub fn with_backend(backend: Backend) -> Self {
        PotionCraftMcp { backend: Arc::new(backend), tool_router: Self::tool_router() }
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
                // Edits run on snapshots (`Session::edit`), so a panicking command leaves the session consistent: keep serving after a poisoned lock
                tokio::task::spawn_blocking(move || h.lock().unwrap_or_else(PoisonError::into_inner).handle(&m, &p))
                    .await
                    .unwrap_or_else(|_| Err(AutomationError::Other(format!("internal error in `{method}`"))))
            }
            Backend::Bridge(b) => match method {
                "command.run" => {
                    let id = p.get("id").and_then(Value::as_str).unwrap_or_default();
                    authorize_command(id, p.get("params").unwrap_or(&Value::Null))?;
                    b.call(method, p).await
                }
                "document.save" if p.get("path").is_none() => b.call("ui.menu.invoke", json!({"id": "file.save"})).await,
                "document.save" | "document.open" | "mol.import" | "drawing.import" | "list.open" | "list.export" | "export.svg" | "export.mol"
                | "nmr.openFile" | "command.batch" => {
                    Err(bad(format!("`{method}` with paths works in headless mode only: the running app reads and writes its own files (use ui_menu_invoke)")))
                }
                _ => b.call(method, p).await,
            },
        }
    }

    async fn run(&self, id: &str, p: Value) -> Result<Value, AutomationError> {
        self.call("command.run", json!({"id": id, "params": p})).await
    }

    async fn bridge_only(&self, method: &str, p: Value) -> Result<Value, AutomationError> {
        if self.is_bridge() {
            self.call(method, p).await
        } else {
            Err(bad(format!(
                "`{method}` needs the running app: start `potioncraft --control <port>` and run `potioncraft-cli mcp --bridge <port>` (headless renders: structure_render)"
            )))
        }
    }
}

// --------------------------------------------------------------------------------------------- Tools

#[tool_router]
impl PotionCraftMcp {
    #[tool(description = "The whole session as JSON: package, graphs, the open graph's nodes (definition, parameters, base \
        parameters, ports, cook errors, timings, mean values), connections, frames, comments, pins, exposed inputs, views and history.")]
    async fn session_inspect(&self) -> Result<CallToolResult, McpError> {
        to_result(self.call("session.inspect", json!({})).await)
    }

    #[tool(description = "List engine commands: id, label, menu path, shortcut, params doc and whether it can run now.")]
    async fn command_list(&self, Parameters(p): Parameters<FilterParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("command.list", params(&p)).await)
    }

    #[tool(description = "Run an engine command by id with JSON params (see command_list). Runs with defaults, never opens a \
        dialog. Commands given host paths are disabled: use package_open, package_save, bitmap_import and outputs_export.")]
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

    #[tool(description = "Formula (Hill order), molecular weight, monoisotopic exact mass, SMILES, atom and bond counts, the same \
        for each fragment, and valence warnings.")]
    async fn structure_info(&self) -> Result<CallToolResult, McpError> {
        to_result(self.run("mol.info", json!({})).await)
    }

    #[tool(description = "Draw a bond: from atom `from` (or a new atom at `at` [x, y]) to atom `to` (or a new atom at `toAt`, or \
        one bond length in the best open direction). Optional order (single, double, triple, aromatic) and element of the new end \
        atom. Coordinates are in bond lengths, y up. Returns {bond, a, b}.")]
    async fn draw_bond(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("draw.bond", Value::Object(p)).await)
    }

    #[tool(description = "Add a molecule from SMILES (aromatic lowercase, brackets, ring closures, stereo marks), laid out \
        in 2D: centred on `at` [x, y] if given, else right of the drawing. Fastest way to draw a known compound. Returns {atoms}.")]
    async fn draw_smiles(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("draw.smiles", Value::Object(p)).await)
    }

    #[tool(description = "Lay out a reaction from reaction SMILES (reactants>reagents>products, molecules separated by `.`) \
        as a scheme with plus signs and an arrow, right of the drawing. Returns {atoms, graphics}.")]
    async fn draw_reaction_smiles(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("draw.reactionSmiles", Value::Object(p)).await)
    }

    #[tool(description = "The reaction on the page: reactants, reagents and products (formula, weight, SMILES), conditions \
        (text over or under the arrow), whether atoms balance and what differs, and reaction SMILES.")]
    async fn reaction_info(&self) -> Result<CallToolResult, McpError> {
        to_result(self.run("reaction.info", json!({})).await)
    }

    #[tool(description = "Put an abbreviated group or a template on the drawing: {name, atom? | at?: [x, y]}. A group \
        (Me, Et, iPr, tBu, Ph, Bn, Ac, Bz, Boc, Cbz, Fmoc, Ts, Ms, Tf, TMS, TBS, OMe, OAc, NHBoc, NO2, CN, CO2H, CO2Me, CF3, …) \
        replaces `atom`, which becomes its attachment atom; a template (pyridine, indole, piperazine, morpholine, \
        naphthalene, adamantane, steroid, …) bonds to `atom` at its usual position. command_run group.list lists them all.")]
    async fn add_group(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("group.add", Value::Object(p)).await)
    }

    #[tool(description = "Drug-likeness per fragment: calculated logP and molar refractivity (Wildman–Crippen), TPSA \
        (Ertl), Lipinski H-bond donors and acceptors, rotatable bonds, rings, aromatic rings, Fsp3, formal charge, rule-of-five \
        violations and the Veber check. Optional {atoms} limits it to the fragments holding those atoms.")]
    async fn structure_properties(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("mol.properties", Value::Object(p)).await)
    }

    #[tool(description = "The reaction table (stoichiometry) for the reaction on the page: per compound its role, formula, \
        MW, the amount typed and the worked-out mmol, mg, mL, equivalents, theoretical mg and % yield; plus the reference and \
        limiting rows. Fill it with reaction_set_amount.")]
    async fn reaction_table(&self) -> Result<CallToolResult, McpError> {
        to_result(self.run("reaction.table", json!({})).await)
    }

    #[tool(description = "Fill in one reaction-table row: {row: key or index from reaction_table, then ONE amount of \
        massMg | mmol | volumeMl | equiv, and optionally density (g/mL), molarity (M), coefficient, reference: true, \
        obtainedMg (products)}. null clears a field. Returns the whole table.")]
    async fn reaction_set_amount(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("reaction.setAmount", Value::Object(p)).await)
    }

    #[tool(description = "Open a 1D NMR spectrum beside the drawing (path relative to the read root): a JCAMP-DX file \
        (.jdx/.dx) or a Bruker experiment folder. It is processed (zero fill, line broadening, FFT, auto phase, baseline), \
        integrated automatically and returned as nmr_info. For a demo use command_run nmr.sample.")]
    async fn nmr_open(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("nmr.openFile", params(&p)).await)
    }

    #[tool(description = "The open NMR spectrum: nucleus, frequency, processing settings, phase, peaks (ppm, height, width), \
        integrals with multiplicity, J and assigned atoms, and the journal report line (e.g. 1H NMR (400 MHz) δ 1.22 (t, J = 7.0 Hz, 3H)). \
        Adjust with command_run nmr.set / nmr.reference / nmr.addIntegral / nmr.normalize / nmr.assign.")]
    async fn nmr_info(&self) -> Result<CallToolResult, McpError> {
        to_result(self.run("nmr.info", json!({})).await)
    }

    #[tool(description = "Place a ring: name benzene, cyclopropane, cyclobutane, cyclopentane, cyclohexane or cycloheptane; \
        centred at `at` [x, y], sharing atom `atom`, or fused on bond `bond`. Returns {atoms} in ring order.")]
    async fn add_ring(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("template.add", Value::Object(p)).await)
    }

    #[tool(description = "Open a .potion document, or a .mol/.sdf file or a drawing from another structure editor (its XML or \
        binary format, recognised by content) as a new drawing (path relative to the read root). Returns the session; \
        `leftOut` lists what an imported drawing could not bring across.")]
    async fn document_open(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("document.open", params(&p)).await)
    }

    #[tool(description = "Save the drawing as .potion (path relative to the write root; omit to save to its own file).")]
    async fn document_save(&self, Parameters(p): Parameters<SaveParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("document.save", params(&p)).await)
    }

    #[tool(description = "Add the structure in a MOL/SDF file (path relative to the read root) to the drawing, right of what is there.")]
    async fn mol_import(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("mol.import", params(&p)).await)
    }

    #[tool(description = "Add a drawing from another structure editor (its XML or binary format; path relative to the read \
        root) to the drawing, right of what is there: structures, arrows, plus signs and text. Returns {atoms, graphics, \
        leftOut}.")]
    async fn drawing_import(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("drawing.import", params(&p)).await)
    }

    #[tool(description = "Open an SD file (path relative to the read root) as a structure list: every record with its data \
        fields, the first drawn. Then list_info pages through it and command_run list.select {index} draws another; an \
        edit stays with its record. Returns the session with list {count, current}.")]
    async fn list_open(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("list.open", params(&p)).await)
    }

    #[tool(description = "The open structure list: {count, current, fields, records: [{index, name, fields, edited}]}. \
        Params {from?=0, count?=50} (500 at most).")]
    async fn list_info(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.run("list.info", Value::Object(p)).await)
    }

    #[tool(description = "Write the open structure list as an SD file (path relative to the write root), edits included; \
        `indices` writes only those records, in that order.")]
    async fn list_export(&self, Parameters(p): Parameters<serde_json::Map<String, Value>>) -> Result<CallToolResult, McpError> {
        to_result(self.call("list.export", Value::Object(p)).await)
    }

    #[tool(description = "Write the drawing as SVG (path relative to the write root).")]
    async fn export_svg(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("export.svg", params(&p)).await)
    }

    #[tool(description = "Write the drawing as a V2000 MOL file (path relative to the write root).")]
    async fn export_mol(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("export.mol", params(&p)).await)
    }

    #[tool(description = "Headless: render the drawing as a PNG (black on white, as exported). Use it to check your work. In \
        bridge mode use ui_screenshot.")]
    async fn structure_render(&self, Parameters(p): Parameters<RenderParams>) -> Result<CallToolResult, McpError> {
        let note = format!("render {}", params(&p));
        image_result(self.call("render", params(&p)).await, &note, false)
    }

    #[tool(description = "Bridge mode: PNG of the whole app window (downscaled to 2048 px a side at most).")]
    async fn ui_screenshot(&self) -> Result<CallToolResult, McpError> {
        image_result(self.bridge_only("ui.screenshot", json!({})).await, "screenshot of the app window", true)
    }

    #[tool(description = "Bridge mode: the app's UI state (tool, canvas camera, atom positions on screen, panels, toasts).")]
    async fn ui_inspect(&self) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.inspect", json!({})).await)
    }

    #[tool(description = "Bridge mode: activate a menu item by id like a click (may open a dialog). ui.menu.list lists ids.")]
    async fn ui_menu_invoke(&self, Parameters(p): Parameters<MenuParams>) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.menu.invoke", params(&p)).await)
    }

    #[tool(description = "Bridge mode: synthesize mouse, keyboard and text input in the app window (clicks and drags on the \
        canvas, shortcuts, typing). Positions are window points (see ui_inspect for atom positions on screen).")]
    async fn ui_input(&self, Parameters(p): Parameters<InputParams>) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.input", params(&p)).await)
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "potioncraft",
    instructions = "PotionCraft chemical structure editor. The drawing is one molecule graph (it may hold several fragments): \
        atoms with element, charge, isotope and 2D position (in bond lengths, y up) and bonds of order single, double, triple \
        or aromatic. Hydrogens are counted from valence. Build with draw_smiles for known compounds, draw_bond (chains grow in a zig-zag when you omit the end), \
        add_ring, add_group (Boc, OMe, Ph, morpholine, …), and command_run for everything else (draw.chain, atom.setElement, atom.setCharge, bond.setOrder, edit.delete, \
        edit.move; see command_list). Reactions: draw_reaction_smiles, or command_run scheme.addArrow / scheme.addPlus / \
        scheme.addText (conditions over the arrow), then reaction_info; amounts, equivalents and yield with reaction_table and reaction_set_amount. NMR: nmr_open or command_run nmr.sample, then nmr_info; nmr.assign links \
        signals to atoms. Check your work with structure_info (formula, weight, \
        SMILES, stereo), structure_properties (logP, TPSA, rule of five) and structure_render, then document_save, export_svg or export_mol. Undo: command_run edit.undo."
)]
impl ServerHandler for PotionCraftMcp {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::Filesystem;
    use bench_potion_engine::Session;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_panic_does_not_wedge_the_session() {
        let mcp = PotionCraftMcp::headless(Headless::new(Session::default(), Filesystem::Denied));
        let Backend::Headless(h) = &*mcp.backend else { panic!("headless") };
        let h2 = h.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _g = h2.lock().unwrap();
            panic!("boom")
        })
        .await;
        assert!(mcp.call("session.inspect", json!({})).await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tools_draw_and_describe_a_molecule() {
        let mcp = PotionCraftMcp::headless(Headless::new(Session::default(), Filesystem::Denied));
        let ring = mcp.add_ring(Parameters(serde_json::from_value(json!({"name": "benzene", "at": [0, 0]})).unwrap())).await.unwrap();
        assert_eq!(ring.is_error, Some(false));
        let bond = mcp.draw_bond(Parameters(serde_json::from_value(json!({"from": 0, "element": "O"})).unwrap())).await.unwrap();
        assert_eq!(bond.is_error, Some(false));
        let info = mcp.call("command.run", json!({"id": "mol.info"})).await.unwrap();
        assert_eq!(info["formula"], "C6H6O");
        let render = mcp.structure_render(Parameters(RenderParams::default())).await.unwrap();
        assert_eq!(render.is_error, Some(false));
    }

    #[test]
    fn oversized_replies_become_errors() {
        let r = ok_json(&json!("x".repeat(crate::budgets::MAX_RESPONSE_BYTES)));
        assert_eq!(r.is_error, Some(true));
    }
}
