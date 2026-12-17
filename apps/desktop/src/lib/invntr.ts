export interface AgentCli {
  name: string;
  installed: boolean;
  path: string;
}

export interface LabStatus {
  platform: string;
  sandbox: string;
  binary_found: boolean;
  binary_path: string;
  instruments_count: number;
  lab_path: string;
  journal_runs: number;
  agents: AgentCli[];
  external_mcps_enabled: number;
}

export interface ExternalMcpServer {
  name: string;
  command: string;
  args: string[];
  enabled: boolean;
  note: string;
}

export interface WaterSliderResult {
  ok: boolean;
  run_id: string;
  q_w: number;
  effectiveness: number;
  yield_l_day: number;
  cost_usd: number;
  max_temp_c: number;
  duration_s: number;
  error: string;
}

export interface BuildPacketResult {
  ok: boolean;
  folder: string;
  files: string[];
  error: string;
}

export interface InstrumentSummary {
  name: string;
  version: string;
  summary: string;
  admission: string;
}

export interface CmdResult {
  ok: boolean;
  stdout: string;
  stderr: string;
}

export interface ReplayResult {
  ok: boolean;
  run_id: string;
  stdout: string;
  stderr: string;
}

export interface SceneGlbResult {
  ok: boolean;
  run_id: string;
  glb_base64: string;
  error: string;
}

export interface JournalRecord {
  id?: string;
  kind?: string;
  instrument?: string;
  status?: string;
  duration_s?: number;
  sandbox?: string;
  values?: Record<string, unknown>;
  [k: string]: unknown;
}

export interface ThreadChunkEvent {
  thread_id: string;
  stream: string;
  text: string;
}

export interface ThreadDoneEvent {
  thread_id: string;
  ok: boolean;
  new_run_ids: string[];
  external_mcps_used: string[];
  error: string;
}

export const isTauri = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function getLabStatus(): Promise<LabStatus> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<LabStatus>("lab_status");
  }
  return {
    platform: "Web Preview",
    sandbox: "Local Sandbox · Ready",
    binary_found: false,
    binary_path: "target/release/invntr",
    instruments_count: 107,
    lab_path: "./lab",
    journal_runs: 0,
    agents: [
      { name: "Claude", installed: true, path: "preview" },
      { name: "Gemini", installed: true, path: "preview" },
      { name: "Codex", installed: false, path: "" },
    ],
    external_mcps_enabled: 0,
  };
}

export async function runWaterSlider(
  widthCm: number,
  humidityPct: number,
  sunHours: number
): Promise<WaterSliderResult> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<WaterSliderResult>("run_water_slider", {
      widthCm,
      humidityPct,
      sunHours,
    });
  }
  return {
    ok: false,
    run_id: "",
    q_w: 0,
    effectiveness: 0,
    yield_l_day: 0,
    cost_usd: 0,
    max_temp_c: 78,
    duration_s: 0,
    error: "Preview mode (launch via `pnpm tauri dev` for live Seatbelt/Landlock runs).",
  };
}

export async function getExternalMcps(): Promise<ExternalMcpServer[]> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<ExternalMcpServer[]>("get_external_mcps");
  }
  return [];
}

export async function saveExternalMcps(
  servers: ExternalMcpServer[]
): Promise<number> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<number>("save_external_mcps", { servers });
  }
  return servers.filter((s) => s.enabled).length;
}

export async function listInstruments(): Promise<InstrumentSummary[]> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<InstrumentSummary[]>("list_instruments");
  }
  return [];
}

export async function admitInstrument(name: string): Promise<CmdResult> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<CmdResult>("admit_instrument", { name });
  }
  return { ok: false, stdout: "", stderr: "Open in Tauri desktop to run admission." };
}

export async function runInstrument(
  name: string,
  args: string[]
): Promise<CmdResult> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<CmdResult>("run_instrument", { name, args });
  }
  return { ok: false, stdout: "", stderr: "Open in Tauri desktop to run instruments." };
}

export async function readJournal(limit = 40): Promise<JournalRecord[]> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<JournalRecord[]>("read_journal", { limit });
  }
  return [];
}

export async function runReplay(runId: string): Promise<ReplayResult> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<ReplayResult>("run_replay", { runId });
  }
  return {
    ok: true,
    run_id: runId,
    stdout: `Preview mode: ${runId} matches recorded fingerprint.`,
    stderr: "",
  };
}

export async function readRunScene(runId: string): Promise<SceneGlbResult> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<SceneGlbResult>("read_run_scene", { runId });
  }
  return {
    ok: false,
    run_id: runId,
    glb_base64: "",
    error: "Open inside Tauri desktop to load scene.glb.",
  };
}

export async function startThreadRun(
  threadId: string,
  agent: string,
  prompt: string,
  study: string
): Promise<void> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("start_thread_run", { threadId, agent, prompt, study });
    return;
  }
  throw new Error("Open inside Tauri desktop (`pnpm tauri dev`) to stream parallel AI threads.");
}

export async function stopThreadRun(threadId: string): Promise<boolean> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<boolean>("stop_thread_run", { threadId });
  }
  return false;
}

export async function exportBuildPacket(payload: {
  project: string;
  widthCm: number;
  humidityPct: number;
  sunHours: number;
  yieldLDay: number;
  costUsd: number;
  maxTempC: number;
  runId: string;
}): Promise<BuildPacketResult> {
  if (isTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<BuildPacketResult>("export_build_packet", payload);
  }
  return {
    ok: false,
    folder: "",
    files: [],
    error: "Open inside Tauri desktop to export Build Packet files to disk.",
  };
}

export async function listenThreadEvents(
  onChunk: (ev: ThreadChunkEvent) => void,
  onDone: (ev: ThreadDoneEvent) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const u1 = await listen<ThreadChunkEvent>("thread-chunk", (e) => onChunk(e.payload));
  const u2 = await listen<ThreadDoneEvent>("thread-done", (e) => onDone(e.payload));
  return () => {
    u1();
    u2();
  };
}
