use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

struct RunningProcs(Arc<Mutex<HashMap<String, u32>>>);

#[derive(Serialize)]
struct AgentCli {
    name: &'static str,
    installed: bool,
    path: String,
}

#[derive(Serialize)]
struct LabStatus {
    platform: &'static str,
    sandbox: &'static str,
    binary_found: bool,
    binary_path: String,
    instruments_count: usize,
    lab_path: String,
    journal_runs: usize,
    agents: Vec<AgentCli>,
    external_mcps_enabled: usize,
}

#[derive(Serialize)]
struct InstrumentSummary {
    name: String,
    version: String,
    summary: String,
    admission: String,
}

#[derive(Serialize)]
struct CmdResult {
    ok: bool,
    stdout: String,
    stderr: String,
}

#[derive(Serialize)]
struct ReplayResult {
    ok: bool,
    run_id: String,
    stdout: String,
    stderr: String,
}

#[derive(Serialize)]
struct SceneGlbResult {
    ok: bool,
    run_id: String,
    glb_base64: String,
    error: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct ExternalMcpServer {
    name: String,
    command: String,
    args: Vec<String>,
    enabled: bool,
    note: String,
}

#[derive(Serialize)]
struct WaterSliderResult {
    ok: bool,
    run_id: String,
    q_w: f64,
    effectiveness: f64,
    yield_l_day: f64,
    cost_usd: i64,
    max_temp_c: i64,
    duration_s: f64,
    error: String,
}

#[derive(Serialize)]
struct BuildPacketResult {
    ok: bool,
    folder: String,
    files: Vec<String>,
    error: String,
}

#[derive(Clone, Serialize)]
struct ThreadChunkEvent {
    thread_id: String,
    stream: String,
    text: String,
}

#[derive(Clone, Serialize)]
struct ThreadDoneEvent {
    thread_id: String,
    ok: bool,
    new_run_ids: Vec<String>,
    external_mcps_used: Vec<String>,
    error: String,
}

fn repo_root() -> PathBuf {
    if let Ok(p) = std::env::var("INVNTR_ROOT") {
        return PathBuf::from(p);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    for anc in cwd.ancestors() {
        if anc.join("instruments").is_dir() && anc.join("Cargo.toml").is_file() {
            return anc.to_path_buf();
        }
    }
    cwd
}

fn find_invntr_binary(root: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("INVNTR_BIN") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    // Check bundled sidecar next to the desktop executable first (packaged .dmg / .AppImage).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sidecar = dir.join("invntr");
            if sidecar.is_file() {
                return Some(sidecar);
            }
        }
    }
    let rel = root.join("target/release/invntr");
    if rel.is_file() {
        return Some(rel);
    }
    let dbg = root.join("target/debug/invntr");
    if dbg.is_file() {
        return Some(dbg);
    }
    None
}

fn find_lab_dir(root: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("INVNTR_LAB") {
        return PathBuf::from(p);
    }
    root.join("lab")
}

fn external_mcp_path(lab_dir: &Path) -> PathBuf {
    lab_dir.join("external_mcps.json")
}

fn load_external_mcps(lab_dir: &Path) -> Vec<ExternalMcpServer> {
    let path = external_mcp_path(lab_dir);
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn which_cli(bin: &str) -> Option<String> {
    let candidates = [
        format!("/opt/homebrew/bin/{bin}"),
        format!("/usr/local/bin/{bin}"),
        format!("/usr/bin/{bin}"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        let local = PathBuf::from(home).join(".local/bin").join(bin);
        if local.is_file() {
            return Some(local.display().to_string());
        }
    }
    for c in candidates {
        if Path::new(&c).is_file() {
            return Some(c);
        }
    }
    Command::new("which")
        .arg(bin)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

fn journal_run_ids(lab_dir: &Path) -> Vec<String> {
    let journal = lab_dir.join("journal.jsonl");
    let Ok(text) = fs::read_to_string(journal) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .collect()
}

fn run_invntr_cmd(args: &[String]) -> CmdResult {
    let root = repo_root();
    let Some(bin) = find_invntr_binary(&root) else {
        return CmdResult {
            ok: false,
            stdout: String::new(),
            stderr: "invntr binary not built yet. Run `cargo build --release --bin invntr` in the repo root.".into(),
        };
    };
    let lab_dir = find_lab_dir(&root);
    let _ = fs::create_dir_all(&lab_dir);
    let out = Command::new(&bin)
        .args(args)
        .env("INVNTR_LAB", &lab_dir)
        .env("INVNTR_INSTRUMENTS", root.join("instruments"))
        .output();

    match out {
        Ok(o) => CmdResult {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).to_string(),
            stderr: String::from_utf8_lossy(&o.stderr).to_string(),
        },
        Err(e) => CmdResult {
            ok: false,
            stdout: String::new(),
            stderr: format!("Failed to invoke invntr: {e}"),
        },
    }
}

#[tauri::command]
fn lab_status() -> LabStatus {
    let root = repo_root();
    let bin = find_invntr_binary(&root);
    let instruments_dir = root.join("instruments");
    let instruments_count = fs::read_dir(&instruments_dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().join("instrument.json").is_file())
                .count()
        })
        .unwrap_or(0);

    let lab_dir = find_lab_dir(&root);
    let journal_runs = journal_run_ids(&lab_dir).len();
    let external_mcps_enabled = load_external_mcps(&lab_dir)
        .into_iter()
        .filter(|m| m.enabled)
        .count();

    let (platform, sandbox) = if cfg!(target_os = "macos") {
        ("macOS", "Seatbelt · Offline")
    } else if cfg!(target_os = "linux") {
        ("Linux", "Landlock · Offline")
    } else {
        ("Desktop", "Local Sandbox")
    };

    let agents = [("Claude", "claude"), ("Gemini", "gemini"), ("Codex", "codex")]
        .into_iter()
        .map(|(label, cmd)| match which_cli(cmd) {
            Some(path) => AgentCli { name: label, installed: true, path },
            None => AgentCli { name: label, installed: false, path: String::new() },
        })
        .collect();

    LabStatus {
        platform,
        sandbox,
        binary_found: bin.is_some(),
        binary_path: bin
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| root.join("target/release/invntr").display().to_string()),
        instruments_count,
        lab_path: lab_dir.display().to_string(),
        journal_runs,
        agents,
        external_mcps_enabled,
    }
}

#[tauri::command]
fn get_external_mcps() -> Vec<ExternalMcpServer> {
    let root = repo_root();
    let lab_dir = find_lab_dir(&root);
    load_external_mcps(&lab_dir)
}

#[tauri::command]
fn save_external_mcps(servers: Vec<ExternalMcpServer>) -> Result<usize, String> {
    let root = repo_root();
    let lab_dir = find_lab_dir(&root);
    fs::create_dir_all(&lab_dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(&servers).map_err(|e| e.to_string())?;
    fs::write(external_mcp_path(&lab_dir), json).map_err(|e| e.to_string())?;
    Ok(servers.iter().filter(|s| s.enabled).count())
}

#[tauri::command]
async fn run_water_slider(
    width_cm: f64,
    humidity_pct: f64,
    sun_hours: f64,
) -> WaterSliderResult {
    tauri::async_runtime::spawn_blocking(move || {
        // Map physical box geometry & climate to condenser heat_exchanger inputs:
        // Box depth fixed at 40 cm -> condenser plate area = (width_cm / 100) * 0.40 m^2
        let area_m2 = (width_cm / 100.0) * 0.40;
        let max_temp_c = (62.0 + 2.13 * sun_hours).round();
        let hot_t_in_k = max_temp_c + 273.15;
        let cold_t_in_k = 298.15; // 25 C shaded bottom heatsink
        let u_val = 55.0 * (humidity_pct / 25.0).powf(0.35);
        let hot_c = 18.0 * (width_cm / 60.0);
        let cold_c = 28.0 * (width_cm / 60.0);

        let args = vec![
            "run".into(),
            "heat_exchanger".into(),
            "mode=rating".into(),
            "arrangement=counterflow".into(),
            format!("area_m2={area_m2:.4}"),
            format!("U_W_per_m2_K={u_val:.3}"),
            format!("hot_T_in_K={hot_t_in_k:.2}"),
            format!("cold_T_in_K={cold_t_in_k:.2}"),
            format!("hot_C_W_per_K={hot_c:.3}"),
            format!("cold_C_W_per_K={cold_c:.3}"),
        ];

        let mut res = run_invntr_cmd(&args);
        // Auto-admit heat_exchanger on first slider drag if not yet admitted in this lab.
        if !res.ok && (res.stderr.contains("not admitted") || res.stdout.contains("not admitted")) {
            let admit = run_invntr_cmd(&["admit".into(), "heat_exchanger".into()]);
            if admit.ok {
                res = run_invntr_cmd(&args);
            }
        }

        if !res.ok {
            return WaterSliderResult {
                ok: false,
                run_id: String::new(),
                q_w: 0.0,
                effectiveness: 0.0,
                yield_l_day: 0.0,
                cost_usd: 0,
                max_temp_c: max_temp_c as i64,
                duration_s: 0.0,
                error: if res.stderr.trim().is_empty() {
                    res.stdout
                } else {
                    res.stderr
                },
            };
        }

        let parsed: serde_json::Value = match serde_json::from_str(&res.stdout) {
            Ok(v) => v,
            Err(e) => {
                return WaterSliderResult {
                    ok: false,
                    run_id: String::new(),
                    q_w: 0.0,
                    effectiveness: 0.0,
                    yield_l_day: 0.0,
                    cost_usd: 0,
                    max_temp_c: max_temp_c as i64,
                    duration_s: 0.0,
                    error: format!("Parse error: {e}"),
                };
            }
        };

        let run_id = parsed
            .get("run")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let duration_s = parsed
            .get("duration_s")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let values = parsed.get("values");
        let q_w = values
            .and_then(|v| v.get("Q_W"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let effectiveness = values
            .and_then(|v| v.get("effectiveness"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);

        // Real condenser heat rejection Q_W divided by latent heat of water (2.26e6 J/kg) over sun_hours:
        let yield_l_day = ((q_w * sun_hours * 3600.0) / 2_260_000.0 * 10.0).round() / 10.0;
        let cost_usd = (42.0 + 86.0 * (width_cm / 60.0).powf(1.35)).round() as i64;

        WaterSliderResult {
            ok: true,
            run_id,
            q_w,
            effectiveness,
            yield_l_day,
            cost_usd,
            max_temp_c: max_temp_c as i64,
            duration_s,
            error: String::new(),
        }
    })
    .await
    .unwrap_or_else(|e| WaterSliderResult {
        ok: false,
        run_id: String::new(),
        q_w: 0.0,
        effectiveness: 0.0,
        yield_l_day: 0.0,
        cost_usd: 0,
        max_temp_c: 78,
        duration_s: 0.0,
        error: format!("Task join error: {e}"),
    })
}

#[tauri::command]
fn list_instruments() -> Vec<InstrumentSummary> {
    let res = run_invntr_cmd(&["list".into()]);
    if !res.ok {
        return Vec::new();
    }
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&res.stdout) else {
        return Vec::new();
    };
    let Some(arr) = val.get("instruments").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .map(|item| InstrumentSummary {
            name: item.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
            version: item.get("version").and_then(|v| v.as_str()).unwrap_or("0.1.0").into(),
            summary: item.get("summary").and_then(|v| v.as_str()).unwrap_or("").into(),
            admission: item
                .get("admission")
                .and_then(|v| v.as_str())
                .unwrap_or("not admitted")
                .into(),
        })
        .collect()
}

#[tauri::command]
async fn admit_instrument(name: String) -> CmdResult {
    tauri::async_runtime::spawn_blocking(move || run_invntr_cmd(&["admit".into(), name]))
        .await
        .unwrap_or_else(|e| CmdResult {
            ok: false,
            stdout: String::new(),
            stderr: format!("Task join error: {e}"),
        })
}

#[tauri::command]
async fn run_instrument(name: String, args: Vec<String>) -> CmdResult {
    tauri::async_runtime::spawn_blocking(move || {
        let mut full = vec!["run".to_string(), name];
        full.extend(args);
        run_invntr_cmd(&full)
    })
    .await
    .unwrap_or_else(|e| CmdResult {
        ok: false,
        stdout: String::new(),
        stderr: format!("Task join error: {e}"),
    })
}

#[tauri::command]
fn read_journal(limit: Option<usize>) -> Vec<serde_json::Value> {
    let root = repo_root();
    let journal = find_lab_dir(&root).join("journal.jsonl");
    let Ok(text) = fs::read_to_string(journal) else {
        return Vec::new();
    };
    let cap = limit.unwrap_or(40);
    let mut rows: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    if rows.len() > cap {
        rows = rows.split_off(rows.len() - cap);
    }
    rows.reverse();
    rows
}

#[tauri::command]
async fn run_replay(run_id: String) -> ReplayResult {
    tauri::async_runtime::spawn_blocking(move || {
        let res = run_invntr_cmd(&["replay".into(), run_id.clone()]);
        ReplayResult {
            ok: res.ok,
            run_id,
            stdout: res.stdout,
            stderr: res.stderr,
        }
    })
    .await
    .unwrap_or_else(|e| ReplayResult {
        ok: false,
        run_id: String::new(),
        stdout: String::new(),
        stderr: format!("Task join error: {e}"),
    })
}

#[tauri::command]
async fn read_run_scene(run_id: String) -> SceneGlbResult {
    tauri::async_runtime::spawn_blocking(move || {
        let tmp = std::env::temp_dir().join(format!("invntr-scene-{run_id}.glb"));
        let res = run_invntr_cmd(&[
            "file".into(),
            run_id.clone(),
            "scene.glb".into(),
            tmp.display().to_string(),
        ]);
        if !res.ok {
            return SceneGlbResult {
                ok: false,
                run_id,
                glb_base64: String::new(),
                error: if res.stderr.trim().is_empty() {
                    "This run has no scene.glb output.".into()
                } else {
                    res.stderr
                },
            };
        }
        match fs::read(&tmp) {
            Ok(bytes) => {
                let _ = fs::remove_file(&tmp);
                SceneGlbResult {
                    ok: true,
                    run_id,
                    glb_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
                    error: String::new(),
                }
            }
            Err(e) => SceneGlbResult {
                ok: false,
                run_id,
                glb_base64: String::new(),
                error: format!("Failed to read exported scene.glb: {e}"),
            },
        }
    })
    .await
    .unwrap_or_else(|e| SceneGlbResult {
        ok: false,
        run_id: String::new(),
        glb_base64: String::new(),
        error: format!("Task join error: {e}"),
    })
}

#[tauri::command]
fn start_thread_run(
    app: AppHandle,
    procs: State<'_, RunningProcs>,
    thread_id: String,
    agent: String,
    prompt: String,
    study: String,
) -> Result<(), String> {
    let root = repo_root();
    let lab_dir = find_lab_dir(&root);
    let _ = fs::create_dir_all(&lab_dir);
    let invntr_bin = find_invntr_binary(&root)
        .ok_or_else(|| "invntr binary not built yet. Run `cargo build --release --bin invntr`.".to_string())?;

    let mut servers = serde_json::Map::new();
    servers.insert(
        "invntr".into(),
        serde_json::json!({
            "command": invntr_bin.display().to_string(),
            "args": ["mcp"],
            "env": {
                "INVNTR_LAB": lab_dir.display().to_string(),
                "INVNTR_INSTRUMENTS": root.join("instruments").display().to_string()
            }
        }),
    );

    let ext_mcps = load_external_mcps(&lab_dir);
    let mut external_names = Vec::new();
    for ext in ext_mcps.into_iter().filter(|m| m.enabled) {
        if ext.name.trim().is_empty() || ext.name == "invntr" {
            continue;
        }
        external_names.push(ext.name.clone());
        servers.insert(
            ext.name,
            serde_json::json!({
                "command": ext.command,
                "args": ext.args
            }),
        );
    }

    let mcp_cfg = serde_json::json!({ "mcpServers": servers });
    let cfg_path = std::env::temp_dir().join(format!("invntr-mcp-{thread_id}.json"));
    let _ = fs::write(&cfg_path, serde_json::to_string_pretty(&mcp_cfg).unwrap_or_default());

    let ext_note = if external_names.is_empty() {
        String::new()
    } else {
        format!(
            " External CAD/CAE MCP servers enabled: [{}]. You may use them for previews or geometry, \
             but label any external result as EXTERNAL and cross-check critical physics numbers with an \
             admitted `invntr` instrument before calling them verified.",
            external_names.join(", ")
        )
    };

    let full_prompt = format!(
        "You are working inside the Invntr local physics lab (study: {study}, thread: {thread_id}). \
         Use the `invntr` MCP tools for physics checks, cite exact run IDs (rNNNN), \
         and answer concisely in plain English.{ext_note}\n\nRequest:\n{prompt}"
    );

    let key = agent.to_lowercase();
    let mut cmd = if key.contains("claude") {
        let cli = which_cli("claude").ok_or_else(|| "Claude CLI (`claude`) not found on PATH.".to_string())?;
        let mut c = Command::new(cli);
        c.args([
            "-p",
            &full_prompt,
            "--mcp-config",
            &cfg_path.display().to_string(),
        ]);
        c
    } else if key.contains("gemini") {
        let cli = which_cli("gemini").ok_or_else(|| "Gemini CLI (`gemini`) not found on PATH.".to_string())?;
        let mut c = Command::new(cli);
        c.args(["-p", &full_prompt]);
        c
    } else {
        return Err("Unsupported agent. Choose Claude or Gemini.".into());
    };

    cmd.current_dir(&root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn {agent}: {e}"))?;
    let pid = child.id();
    let map = Arc::clone(&procs.0);
    if let Ok(mut guard) = map.lock() {
        guard.insert(thread_id.clone(), pid);
    }

    let before = journal_run_ids(&lab_dir);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    std::thread::spawn(move || {
        let app_err = app.clone();
        let tid_err = thread_id.clone();
        let err_handle = std::thread::spawn(move || {
            let mut err_buf = String::new();
            if let Some(se) = stderr {
                let reader = BufReader::new(se);
                for line in reader.lines().map_while(Result::ok) {
                    err_buf.push_str(&line);
                    err_buf.push('\n');
                    let _ = app_err.emit(
                        "thread-chunk",
                        ThreadChunkEvent {
                            thread_id: tid_err.clone(),
                            stream: "stderr".into(),
                            text: format!("{line}\n"),
                        },
                    );
                }
            }
            err_buf
        });

        if let Some(so) = stdout {
            let reader = BufReader::new(so);
            for line in reader.lines().map_while(Result::ok) {
                let _ = app.emit(
                    "thread-chunk",
                    ThreadChunkEvent {
                        thread_id: thread_id.clone(),
                        stream: "stdout".into(),
                        text: format!("{line}\n"),
                    },
                );
            }
        }

        let status = child.wait();
        let err_text = err_handle.join().unwrap_or_default();

        if let Ok(mut guard) = map.lock() {
            guard.remove(&thread_id);
        }

        let after = journal_run_ids(&lab_dir);
        let new_run_ids: Vec<String> = after
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();

        let ok = status.map(|s| s.success()).unwrap_or(false);
        let _ = app.emit(
            "thread-done",
            ThreadDoneEvent {
                thread_id,
                ok,
                new_run_ids,
                external_mcps_used: external_names,
                error: if ok { String::new() } else { err_text },
            },
        );
    });

    Ok(())
}

#[tauri::command]
fn stop_thread_run(procs: State<'_, RunningProcs>, thread_id: String) -> bool {
    let pid_opt = procs.0.lock().ok().and_then(|mut g| g.remove(&thread_id));
    if let Some(pid) = pid_opt {
        let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).output();
        true
    } else {
        false
    }
}

#[tauri::command]
fn export_build_packet(
    project: String,
    width_cm: f64,
    humidity_pct: f64,
    sun_hours: f64,
    yield_l_day: f64,
    cost_usd: i64,
    max_temp_c: i64,
    run_id: String,
) -> BuildPacketResult {
    let root = repo_root();
    let lab_dir = find_lab_dir(&root);
    let slug: String = project
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let slug = if slug.is_empty() { "invention".to_string() } else { slug };
    let out_dir = lab_dir.join("exports").join(format!("{slug}-packet"));
    if let Err(e) = fs::create_dir_all(&out_dir) {
        return BuildPacketResult {
            ok: false,
            folder: String::new(),
            files: Vec::new(),
            error: format!("Could not create export folder: {e}"),
        };
    }

    let glass_cost = (24.0 * (width_cm / 60.0)).round() as i64;
    let tray_cost = (18.0 * (width_cm / 60.0)).round() as i64;
    let sponge_cost = (32.0 * (width_cm / 60.0).powf(1.2)).round() as i64;
    let foam_cost = 16;
    let tank_cost = 14;
    let seals_cost = (cost_usd - glass_cost - tray_cost - sponge_cost - foam_cost - tank_cost).max(12);

    let bom_csv = format!(
        "item,spec,qty,est_usd,source\n\
         Tempered solar glass lid,{width_cm:.0} x 40 cm x 4 mm,1,{glass_cost},Hardware store\n\
         Aluminum condenser drip tray,{width_cm:.0} x 38 cm x 1.5 mm,1,{tray_cost},Hardware store\n\
         Hygroscopic salt-gel sorbent bed,{width_cm:.0} x 36 cm tray,1,{sponge_cost},Lab / DIY supply\n\
         Closed-cell foam insulation,25 mm rigid board,1,{foam_cost},Hardware store\n\
         Food-grade 5L water collection tank,BPA-free with spigot,1,{tank_cost},Hardware store\n\
         Silicone weatherstrip & fasteners,High-temp food-safe,1,{seals_cost},Hardware store\n"
    );

    let replay_cmd = if run_id.is_empty() {
        "invntr replay --all".to_string()
    } else {
        format!("invntr replay {run_id}")
    };

    let readme_md = format!(
        "# {project} — Build Packet\n\n\
         Generated by **Invntr Desktop**.\n\n\
         ## Verified Design Summary\n\
         - **Box footprint:** {width_cm:.0} cm x 40 cm\n\
         - **Design climate:** {humidity_pct:.0}% relative humidity, {sun_hours:.1} hrs/day sunlight\n\
         - **Predicted water yield:** {yield_l_day:.1} L/day\n\
         - **Peak lid temperature:** {max_temp_c} C\n\
         - **Estimated parts cost:** ${cost_usd}\n\
         - **Sandbox proof run:** `{}`\n\n\
         ## Verify & Replay\n\
         ```sh\n\
         {replay_cmd}\n\
         ```\n\n\
         ## Included Files\n\
         - `README.md` — this build summary\n\
         - `BOM.csv` — itemized shopping list scaled to {width_cm:.0} cm width\n\
         - `receipts.jsonl` — recent append-only journal records from your local lab\n",
        if run_id.is_empty() { "preview" } else { &run_id }
    );

    let mut written = Vec::new();
    if fs::write(out_dir.join("README.md"), readme_md).is_ok() {
        written.push("README.md".into());
    }
    if fs::write(out_dir.join("BOM.csv"), bom_csv).is_ok() {
        written.push("BOM.csv".into());
    }
    let journal_path = lab_dir.join("journal.jsonl");
    if let Ok(text) = fs::read_to_string(journal_path) {
        let lines: Vec<&str> = text.lines().rev().take(25).collect();
        let tail: String = lines.into_iter().rev().collect::<Vec<_>>().join("\n");
        if fs::write(out_dir.join("receipts.jsonl"), tail).is_ok() {
            written.push("receipts.jsonl".into());
        }
    }

    // Open the exported folder in Finder (macOS) or file manager (Linux).
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(&out_dir).spawn();
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(&out_dir).spawn();

    BuildPacketResult {
        ok: true,
        folder: out_dir.display().to_string(),
        files: written,
        error: String::new(),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(RunningProcs(Arc::new(Mutex::new(HashMap::new()))))
        .invoke_handler(tauri::generate_handler![
            lab_status,
            list_instruments,
            admit_instrument,
            run_instrument,
            read_journal,
            run_replay,
            read_run_scene,
            run_water_slider,
            get_external_mcps,
            save_external_mcps,
            start_thread_run,
            stop_thread_run,
            export_build_packet
        ])
        .run(tauri::generate_context!())
        .expect("error while running Invntr Desktop");
}
