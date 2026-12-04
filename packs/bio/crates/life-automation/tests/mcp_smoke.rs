//! The MCP server end to end: a real rmcp client talks to `LifeCraftMcp` over an in-process pipe.
//! Read root `tests/corpus`, write root a temp dir.

use std::path::{Path, PathBuf};

use bench_life_automation::{AuthorizedWorkspace, Filesystem, Headless, LifeCraftMcp};
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

type Client = RunningService<RoleClient, ()>;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus")
}

fn write_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lc-mcp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn connect(write: &Path) -> Client {
    let ws = AuthorizedWorkspace::new(Some(&corpus()), Some(write)).unwrap();
    let server = LifeCraftMcp::headless(Headless::new(Headless::default_session(), Filesystem::Workspace(ws)));
    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    ().serve(client_io).await.unwrap()
}

/// (is_error, text of the first content block)
async fn call(c: &Client, tool: &'static str, args: Value) -> (bool, String) {
    let r: CallToolResult = c.call_tool(CallToolRequestParams::new(tool).with_arguments(args.as_object().cloned().unwrap_or_default())).await.unwrap();
    let text = r.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()).unwrap_or_default();
    (r.is_error == Some(true), text)
}

async fn ok(c: &Client, tool: &'static str, args: Value) -> Value {
    let (err, text) = call(c, tool, args).await;
    assert!(!err, "{tool} failed: {text}");
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

#[tokio::test(flavor = "multi_thread")]
async fn open_cut_edit_undo_save_and_read_back() {
    let write = write_root("flow");
    let c = connect(&write).await;

    let opened = ok(&c, "document_open", json!({"path": "L09137.gb"})).await;
    assert_eq!(opened["docs"].as_array().map(Vec::len), Some(1), "{opened}");

    let sites = ok(&c, "command_run", json!({"id": "enzyme.sites"})).await;
    assert!(sites.to_string().contains("EcoRI"), "{sites}");
    assert!(sites.to_string().contains("HindIII"), "{sites}");

    ok(&c, "command_run", json!({"id": "seq.insert", "params": {"at": 1, "bases": "G"}})).await;
    let info = ok(&c, "command_run", json!({"id": "seq.info"})).await;
    assert_eq!(info["length"], 2687);
    ok(&c, "command_run", json!({"id": "edit.undo"})).await;
    let info = ok(&c, "command_run", json!({"id": "seq.info"})).await;
    assert_eq!(info["length"], 2686);

    let saved = ok(&c, "document_save", json!({"path": "out.gb"})).await;
    assert_eq!(saved["path"], "out.gb");

    let want = bench_life_engine::formats::read(&std::fs::read(corpus().join("L09137.gb")).unwrap(), "L09137.gb").unwrap();
    let got = bench_life_engine::formats::read(&std::fs::read(write.join("out.gb")).unwrap(), "out.gb").unwrap();
    assert_eq!(got.records[0].seq, want.records[0].seq);
    assert_eq!(got.records[0].topology, want.records[0].topology);

    // plain Save now writes the same place; the session shows it
    ok(&c, "command_run", json!({"id": "seq.insert", "params": {"at": 1, "bases": "T"}})).await;
    ok(&c, "document_save", json!({})).await;
    let again = bench_life_engine::formats::read(&std::fs::read(write.join("out.gb")).unwrap(), "out.gb").unwrap();
    assert_eq!(again.records[0].seq.len(), 2687);
    let session = ok(&c, "session_inspect", json!({})).await;
    assert_eq!(session["docs"][0]["path"], "out.gb");
    assert_eq!(session["docs"][0]["dirty"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn paths_outside_the_roots_are_errors() {
    let write = write_root("escape");
    let c = connect(&write).await;
    for p in ["../../etc/passwd", "/etc/passwd", "../tests/corpus/L09137.gb", "nope.gb", ""] {
        let (err, text) = call(&c, "document_open", json!({"path": p})).await;
        assert!(err, "document_open {p:?} was accepted: {text}");
    }
    let (err, _) = call(&c, "command_run", json!({"id": "file.open", "params": {"path": "/etc/passwd"}})).await;
    assert!(err);
    ok(&c, "document_open", json!({"path": "L09137.gb"})).await;
    for p in ["../x.gb", "/tmp/lc-mcp-escape.gb", "sub/x.gb"] {
        let (err, text) = call(&c, "document_save", json!({"path": p})).await;
        assert!(err, "document_save {p:?} was accepted: {text}");
    }
    assert!(!Path::new("/tmp/lc-mcp-escape.gb").exists());
    // the read root is not writable
    assert!(!corpus().join("x.gb").exists());
    let (err, _) = call(&c, "document_save", json!({"format": "fasta"})).await;
    assert!(err, "no path and no document path: refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tool_list_and_a_bad_batch() {
    let c = connect(&write_root("tools")).await;
    let mut names: Vec<String> = c.list_all_tools().await.unwrap().into_iter().map(|t| t.name.to_string()).collect();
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

    ok(&c, "document_open", json!({"path": "L09137.gb"})).await;
    let (err, text) = call(&c, "command_batch", json!({"steps": [{"id": "seq.select", "params": {"from": 1, "to": 3}}, {"id": "nope"}]})).await;
    assert!(err, "{text}");
    let reply: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((reply["completed"].clone(), reply["failed"]["step"].clone()), (json!(1), json!(2)), "{text}");
    // hostile params give errors, not crashes
    for params in [json!({"at": -5, "bases": "G"}), json!({"at": 1e30, "bases": "G"}), json!({"at": 1, "bases": 5}), json!("x")] {
        let (err, _) = call(&c, "command_run", json!({"id": "seq.insert", "params": params})).await;
        assert!(err);
    }
    ok(&c, "session_inspect", json!({})).await;
}

/// S2 spec §4: open pBR322, design primers for tet, add the best pair, run PCR, save the product
#[tokio::test(flavor = "multi_thread")]
async fn design_primers_run_pcr_and_save_the_product() {
    let write = write_root("pcr");
    let c = connect(&write).await;
    ok(&c, "document_open", json!({"path": "J01749.gb"})).await;

    let designed = ok(&c, "command_run", json!({"id": "primer.design", "params": {"start": 86, "end": 1276}})).await;
    let best = designed["pairs"][0].clone();
    assert!(best.is_object(), "{designed}");
    let pair = json!({"forward_oligo": best["forward"]["oligo"], "reverse_oligo": best["reverse"]["oligo"], "names": {"forward": "tetF", "reverse": "tetR"}});
    let added = ok(&c, "command_run", json!({"id": "primer.add_pair", "params": {"pair": pair}})).await;
    let idx = added["added"].as_array().cloned().unwrap_or_default();
    assert_eq!(idx.len(), 2, "{added}");

    let pcr = ok(&c, "command_run", json!({"id": "pcr.run", "params": {"forward": idx[0], "reverse": idx[1]}})).await;
    assert_eq!(pcr["length"], best["product_len"], "{pcr}");
    let session = ok(&c, "session_inspect", json!({})).await;
    // the product is the active document, so document_save writes it and not the template
    assert_eq!(session["active"], pcr["doc"], "{session}");

    let saved = ok(&c, "document_save", json!({"path": "tet-pcr.gb"})).await;
    assert_eq!(saved["path"], "tet-pcr.gb");
    let back = bench_life_engine::formats::read(&std::fs::read(write.join("tet-pcr.gb")).unwrap(), "tet-pcr.gb").unwrap();
    let rec = &back.records[0];
    assert_eq!(Some(rec.seq.len() as u64), best["product_len"].as_u64());
    assert_eq!(rec.topology, bench_life_engine::core::Topology::Linear);
    let fo = best["forward"]["oligo"].as_str().unwrap_or_default();
    assert!(rec.seq.to_ascii_uppercase().starts_with(fo.as_bytes()), "product starts with the forward primer");
    let primers: Vec<String> = rec.features.iter().filter(|f| f.kind == "primer_bind").map(|f| f.label()).collect();
    assert_eq!(primers, ["tetF", "tetR"]);
    assert!(rec.header.blocks.iter().any(|(k, v)| k == "COMMENT" && v.contains("PCR product of")), "{:?}", rec.header.blocks);
}

/// S3 spec §4: open two plasmids, cut both, plan the clone, make it, read its history and save it
#[tokio::test(flavor = "multi_thread")]
async fn digest_two_plasmids_clone_them_and_save_the_construct() {
    let write = write_root("clone");
    let c = connect(&write).await;
    ok(&c, "document_open", json!({"path": "J01749.gb"})).await;
    ok(&c, "document_open", json!({"path": "L09137.gb"})).await;
    let enzymes = json!(["EcoRI", "HindIII"]);

    for doc in [1, 2] {
        let cut = ok(&c, "command_run", json!({"id": "digest.fragments", "params": {"doc": doc, "enzymes": enzymes}})).await;
        let fragments = cut["fragments"].as_array().cloned().unwrap_or_default();
        assert_eq!(fragments.len(), 2, "document {doc}: {cut}");
        for f in &fragments {
            // a sticky end makes the footprint longer than the double-stranded piece
            assert!(f["footprint_length"].as_u64() > f["length"].as_u64(), "{f}");
            assert_eq!(f["left"]["kind"], "five_prime", "{f}");
        }
    }

    let params = json!({"method": "restriction", "docs": [1, 2], "enzymes": enzymes, "circular": true});
    let plan = ok(&c, "command_run", json!({"id": "clone.plan", "params": params})).await;
    let assemblies = plan["assemblies"].as_array().cloned().unwrap_or_default();
    assert!(assemblies.len() > 1, "{plan}");
    // several constructs and no choice is an error that lists them, never a silent pick
    let (err, text) = call(&c, "command_run", json!({"id": "clone.run", "params": params})).await;
    assert!(err && text.contains("assembly"), "{text}");

    let wanted = assemblies[0]["length"].clone();
    let mut run = params.clone();
    run["assembly"] = json!(1);
    run["name"] = json!("pBR322-pUC19");
    let made = ok(&c, "command_run", json!({"id": "clone.run", "params": run})).await;
    assert_eq!(made["length"], wanted, "{made}");

    let history = ok(&c, "command_run", json!({"id": "history.list", "params": {"doc": made["doc"]}})).await;
    let steps = history["steps"].as_array().cloned().unwrap_or_default();
    let kinds: Vec<&str> = steps.iter().map(|s| s["kind"].as_str().unwrap_or_default()).collect();
    assert_eq!(kinds, ["digest", "digest", "digest", "digest", "ligate"], "all four pieces went in: {history}");
    assert_eq!(steps[4]["refs"], json!([1, 2, 3, 4]), "the join names the digests it used: {history}");
    let check = ok(&c, "command_run", json!({"id": "history.check", "params": {"doc": made["doc"]}})).await;
    let parents = check["parents"].as_array().cloned().unwrap_or_default();
    assert_eq!(parents.len(), 2, "{check}");
    assert!(parents.iter().all(|p| p["matches"] == json!(true)), "both parents are open and unchanged: {check}");

    let saved = ok(&c, "document_save", json!({"path": "construct.gb"})).await;
    assert_eq!(saved["path"], "construct.gb");
    let back = bench_life_engine::formats::read(&std::fs::read(write.join("construct.gb")).unwrap(), "construct.gb").unwrap();
    let rec = &back.records[0];
    assert_eq!(Some(rec.seq.len() as u64), wanted.as_u64());
    assert_eq!(rec.topology, bench_life_engine::core::Topology::Circular);
    assert_eq!(bench_life_engine::bio::History::of_record(rec).steps.len(), 5, "the history saved and reopened with the file");
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_a_sanger_read_record_it_and_read_the_step_back() {
    let write = write_root("sanger");
    let c = connect(&write).await;
    // a reference built around the read's trimmed bases, with one substitution 50 bases in
    let read = corpus().join("sanger/Sample_3_27F.ab1");
    let t = bench_life_engine::formats::read_trace(&std::fs::read(&read).unwrap(), "Sample_3_27F.ab1").unwrap();
    let mut bases = t.bases[t.trim(0.05)].to_vec();
    bases[50] = if bases[50] == b'A' { b'C' } else { b'A' };
    let seq = format!("{}{}{}", "GATTACA".repeat(40), String::from_utf8_lossy(&bases), "CCGGTA".repeat(40));
    ok(&c, "command_run", json!({"id": "file.new", "params": {"name": "amplicon", "seq": seq}})).await;

    let v = ok(&c, "command_run", json!({"id": "sanger.verify", "params": {"path": "sanger/Sample_3_27F.ab1"}})).await;
    assert_eq!((v["verdict"].as_str(), v["index"].as_u64(), v["strand"].as_str(), v["count"].as_u64()), (Some("one"), Some(1), Some("+"), Some(1)), "{v}");
    assert_eq!(v["diffs"][0]["at"], 331, "1-based: 280 flank bases, then the 51st read base");
    let d = ok(&c, "command_run", json!({"id": "sanger.diffs", "params": {"index": 1}})).await;
    assert_eq!(d["diffs"], v["diffs"]);
    // a host path is still refused
    let (err, text) = call(&c, "command_run", json!({"id": "sanger.verify", "params": {"path": read.display().to_string()}})).await;
    assert!(err, "{text}");

    ok(&c, "command_run", json!({"id": "sanger.record", "params": {"index": 1}})).await;
    let saved = ok(&c, "document_save", json!({"path": "amplicon.gb"})).await;
    assert_eq!(saved["path"], "amplicon.gb");

    // reopen what was written and read the step back
    let bytes = std::fs::read(write.join("amplicon.gb")).unwrap();
    use base64::Engine as _;
    let opened = ok(
        &c,
        "command_run",
        json!({"id": "file.open_bytes", "params": {"name": "amplicon.gb", "base64": base64::engine::general_purpose::STANDARD.encode(bytes)}}),
    )
    .await;
    let doc = opened["docs"][0].clone();
    let history = ok(&c, "command_run", json!({"id": "history.list", "params": {"doc": doc}})).await;
    let steps = history["steps"].as_array().cloned().unwrap_or_default();
    assert_eq!(steps.len(), 1, "{history}");
    assert_eq!(steps[0]["kind"], "verify", "{history}");
    let text = steps[0]["text"].as_str().unwrap_or_default();
    assert!(text.starts_with("read=Sample_3_27F.ab1 strand=+ diffs=1 trim="), "{text}");
}

/// Bridge mode logs each forwarded command once, as `mcp`: the server it forwards to (here
/// `lifecraft-cli serve`'s RPC, with a log of its own on the same file) sees `run_logged` and skips it
#[tokio::test(flavor = "multi_thread")]
async fn bridge_mode_logs_each_command_once() {
    use bench_life_automation::{BridgeClient, RunLog, Via, rpc};
    let run = write_root("bridge-log");
    let served = Headless::new(Headless::default_session(), Filesystem::Denied).with_run_log(Some(RunLog::new(&run, Via::Control, "v")));
    let served = std::sync::Arc::new(std::sync::Mutex::new(served));
    let token = "0123456789abcdef0123".to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    let t = token.clone();
    std::thread::spawn(move || rpc::serve_tcp(0, served, t, |a| tx.send(a).unwrap()));
    let port = rx.recv().unwrap().port();
    let server = LifeCraftMcp::bridge(BridgeClient::new(port, token)).with_run_log(Some(RunLog::new(&run, Via::Mcp, "v")));
    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    let c: Client = ().serve(client_io).await.unwrap();
    ok(&c, "command_run", json!({"id": "file.new", "params": {"seq": "GAATTC"}})).await;
    ok(&c, "command_run", json!({"id": "enzyme.sites"})).await;
    assert!(call(&c, "command_run", json!({"id": "seq.info", "params": {"doc": 9}})).await.0);
    let text = std::fs::read_to_string(run.join("run.jsonl")).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let got: Vec<(&str, &str, bool)> = lines.iter().map(|l| (l["via"].as_str().unwrap(), l["command"].as_str().unwrap(), l["ok"].as_bool().unwrap())).collect();
    assert_eq!(got, [("mcp", "file.new", true), ("mcp", "enzyme.sites", true), ("mcp", "seq.info", false)], "{text}");
    // without a log on the bridge, the server it forwards to logs the command itself
    let unlogged = LifeCraftMcp::bridge(BridgeClient::new(port, "0123456789abcdef0123".into()));
    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(running) = unlogged.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    let c: Client = ().serve(client_io).await.unwrap();
    ok(&c, "command_run", json!({"id": "seq.info"})).await;
    let text = std::fs::read_to_string(run.join("run.jsonl")).unwrap();
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!((last["via"].as_str(), last["command"].as_str(), text.lines().count()), (Some("control"), Some("seq.info"), 4));
}
