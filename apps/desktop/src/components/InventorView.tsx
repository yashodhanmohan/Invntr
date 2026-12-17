import { useEffect, useRef, useState } from "react";
import {
  WATER_RECEIPTS,
  computeWaterMetrics,
  type ReceiptInfo,
  type WaterParams,
} from "../data/inventions";
import {
  exportBuildPacket,
  readJournal,
  readRunScene,
  runWaterSlider,
  type WaterSliderResult,
} from "../lib/invntr";
import { GlbViewer } from "./GlbViewer";

export interface ThreadMessage {
  role: "user" | "agent";
  agent?: string;
  text: string;
  runIds?: string[];
  externalMcps?: string[];
  error?: boolean;
}

export interface AgentThread {
  id: string;
  name: string;
  agent: "Claude" | "Gemini";
  status: "idle" | "running" | "done" | "error";
  subtitle: string;
  messages: ThreadMessage[];
  streamBuffer: string;
}

interface Props {
  projectTitle: string;
  threads: AgentThread[];
  activeThreadId: string;
  onSelectThread: (id: string) => void;
  onSendInThread: (threadId: string, prompt: string, agent: "Claude" | "Gemini") => void;
  onStopThread: (threadId: string) => void;
  onSpawnStressTest: () => void;
  onNewInvention: () => void;
  onOpenCompare: () => void;
  onInspectReceipt: (r: ReceiptInfo) => void;
  onSliderRunDone?: () => void;
}

const DEFAULT_PARAMS: WaterParams = {
  widthCm: 60,
  humidityPct: 25,
  sunHours: 7.5,
};

export function InventorView({
  projectTitle,
  threads,
  activeThreadId,
  onSelectThread,
  onSendInThread,
  onStopThread,
  onSpawnStressTest,
  onNewInvention,
  onOpenCompare,
  onInspectReceipt,
  onSliderRunDone,
}: Props) {
  const [params, setParams] = useState<WaterParams>(DEFAULT_PARAMS);
  const [sandboxRes, setSandboxRes] = useState<WaterSliderResult | null>(null);
  const [sandboxBusy, setSandboxBusy] = useState(false);
  const [draft, setDraft] = useState("");
  const [viewMode, setViewMode] = useState<"cutaway" | "3d" | "cycle">("cutaway");
  const [sceneGlb, setSceneGlb] = useState<{ runId: string; data: string } | null>(null);
  const [sceneMsg, setSceneMsg] = useState<string>("");
  const [exportMsg, setExportMsg] = useState<string>("");
  const [protoStats, setProtoStats] = useState<{ file: string; count: number; mean: number } | null>(null);
  const csvInputRef = useRef<HTMLInputElement | null>(null);

  const activeThread = threads.find((t) => t.id === activeThreadId) || threads[0];
  const [composerAgent, setComposerAgent] = useState<"Claude" | "Gemini">(
    activeThread?.agent || "Claude"
  );

  // Debounced real sandbox execution whenever the user drags a Tinker Live slider!
  useEffect(() => {
    let cancelled = false;
    const timer = setTimeout(async () => {
      setSandboxBusy(true);
      try {
        const res = await runWaterSlider(params.widthCm, params.humidityPct, params.sunHours);
        if (!cancelled && res.ok) {
          setSandboxRes(res);
          onSliderRunDone?.();
        }
      } finally {
        if (!cancelled) setSandboxBusy(false);
      }
    }, 180);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [params.widthCm, params.humidityPct, params.sunHours, onSliderRunDone]);

  const fallback = computeWaterMetrics(params);
  const metrics = sandboxRes?.ok
    ? {
        yieldL: sandboxRes.yield_l_day,
        costUsd: sandboxRes.cost_usd,
        maxTempC: sandboxRes.max_temp_c,
      }
    : fallback;
  const isModified =
    params.widthCm !== DEFAULT_PARAMS.widthCm ||
    params.humidityPct !== DEFAULT_PARAMS.humidityPct ||
    params.sunHours !== DEFAULT_PARAMS.sunHours;

  const rules = [
    { id: "1", name: "Makes at least 5 L of water/day", val: `${metrics.yieldL} L/day`, ok: metrics.yieldL >= 5.0 },
    { id: "2", name: "Parts cost under $150 total", val: `$${metrics.costUsd}`, ok: metrics.costUsd <= 150 },
    { id: "3", name: "Needs zero wall electricity", val: "0 W", ok: true },
    { id: "4", name: "Safe in 45 C summer sun", val: `${metrics.maxTempC} C max`, ok: metrics.maxTempC <= 90 },
  ];
  const passCount = rules.filter((r) => r.ok).length;

  const handleSwitchView = async (mode: "cutaway" | "3d" | "cycle") => {
    setViewMode(mode);
    if (mode !== "3d") return;
    setSceneMsg("Looking for latest 3D scene.glb in local journal…");
    const runs = await readJournal(30);
    for (const r of runs) {
      if (!r.id) continue;
      const res = await readRunScene(String(r.id));
      if (res.ok && res.glb_base64) {
        setSceneGlb({ runId: res.run_id, data: res.glb_base64 });
        setSceneMsg("");
        return;
      }
    }
    setSceneGlb(null);
    setSceneMsg("No 3D scene.glb in lab/journal.jsonl yet. Run `solid`, `acoustics`, or `fea3d` in Local Lab to view live 3D here.");
  };

  const handleExportPacket = async () => {
    setExportMsg("Exporting Build Packet…");
    const res = await exportBuildPacket({
      project: projectTitle,
      widthCm: params.widthCm,
      humidityPct: params.humidityPct,
      sunHours: params.sunHours,
      yieldLDay: metrics.yieldL,
      costUsd: metrics.costUsd,
      maxTempC: metrics.maxTempC,
      runId: sandboxRes?.run_id || "",
    });
    setExportMsg(
      res.ok
        ? `Exported ${res.files.length} files to ${res.folder}`
        : res.error || "Export failed"
    );
  };

  const handleCsvFile = (file: File | undefined) => {
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const text = String(reader.result || "");
      const nums: number[] = [];
      for (const line of text.split(/\r?\n/)) {
        const parts = line.split(",").map((s) => s.trim());
        const last = Number(parts[parts.length - 1]);
        if (Number.isFinite(last) && parts[parts.length - 1] !== "") {
          nums.push(last);
        }
      }
      if (nums.length > 0) {
        const mean = nums.reduce((a, b) => a + b, 0) / nums.length;
        setProtoStats({ file: file.name, count: nums.length, mean: +mean.toFixed(2) });
      }
    };
    reader.readAsText(file);
  };

  const handleSend = () => {
    const text = draft.trim();
    if (!text || !activeThread || activeThread.status === "running") return;
    setDraft("");
    onSendInThread(activeThread.id, text, composerAgent);
  };

  const dotFor = (status: AgentThread["status"]) =>
    status === "running"
      ? "warn"
      : status === "done"
        ? "ok"
        : status === "error"
          ? "bad"
          : "muted";

  return (
    <div className="workspace">
      {/* LEFT RAIL: PARALLEL THREADS */}
      <aside className="rail">
        <div className="rail-top">
          <div className="rail-cta">
            <button className="btn full" onClick={onNewInvention}>
              + New Invention
            </button>
          </div>
          <div className="rail-section">
            <div className="eyebrow">Active Project · Parallel Threads</div>
            <div style={{ fontSize: 14, fontWeight: 700, marginBottom: 4 }}>{projectTitle}</div>

            {threads.map((t) => (
              <button
                key={t.id}
                className={`rail-item ${t.id === activeThread?.id ? "active" : ""}`}
                onClick={() => {
                  onSelectThread(t.id);
                  setComposerAgent(t.agent);
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", width: "100%" }}>
                  <span className="rail-item-title">
                    <span className={`dot ${dotFor(t.status)}`} />
                    {t.name}
                  </span>
                  {t.status === "running" && <span className="tag warn">LIVE</span>}
                </div>
                <div className="rail-item-sub">
                  {t.agent} · {t.status === "running" ? "Streaming…" : t.subtitle}
                </div>
              </button>
            ))}

            <button className="btn warn full" style={{ marginTop: 4 }} onClick={onSpawnStressTest}>
              + Spawn Stress-Test Thread
            </button>

            <div className="eyebrow" style={{ marginTop: 14 }}>Other Projects</div>
            <div className="rail-item">
              <div className="rail-item-title">Cool My Room (Zero Power)</div>
              <div className="rail-item-sub">4/4 PASS · -7 C indoor drop</div>
            </div>
            <div className="rail-item">
              <div className="rail-item-title">Pocket Camping Wind Charger</div>
              <div className="rail-item-sub">3/4 PASS · phone in 2 hrs</div>
            </div>
            <div className="rail-item">
              <div className="rail-item-title">Quiet Balcony Delivery Pad</div>
              <div className="rail-item-sub">Testing · 38 dB whisper</div>
            </div>
          </div>
        </div>

        <div className="rail-footer">
          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
            <span className="dot ok" />
            <span className="mono" style={{ fontSize: 10, fontWeight: 700, color: "var(--ok)" }}>
              LOCAL LAB · PARALLEL MCP
            </span>
          </div>
          <div className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
            {threads.filter((t) => t.status === "running").length} running ·{" "}
            {threads.length} threads in project
          </div>
        </div>
      </aside>

      {/* CENTER: LIVE STREAMING THREAD */}
      <section className="thread-col">
        <div className="pane-header">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <strong>{activeThread?.name}</strong>
            <span className="tag muted">{activeThread?.agent} · MCP</span>
          </div>
          {activeThread?.status === "running" ? (
            <button className="btn warn" onClick={() => onStopThread(activeThread.id)}>
              Stop
            </button>
          ) : (
            <button
              className="btn"
              onClick={() => setParams({ ...params, widthCm: Math.min(90, params.widthCm + 10) })}
            >
              + Try Variation
            </button>
          )}
        </div>

        <div className="thread-stream">
          {activeThread?.messages.map((m, idx) =>
            m.role === "user" ? (
              <div key={idx} className="msg-user">
                <div className="eyebrow">You</div>
                <div style={{ fontSize: 13 }}>{m.text}</div>
              </div>
            ) : (
              <div key={idx} className="msg-agent">
                <div
                  className="eyebrow"
                  style={{ color: m.error ? "var(--bad)" : "var(--act)" }}
                >
                  {(m.agent || activeThread.agent).toUpperCase()} ·{" "}
                  {m.error ? "ERROR" : "LOCAL PHYSICS LAB"}
                </div>
                <div style={{ fontSize: 13, whiteSpace: "pre-wrap" }}>{m.text}</div>
                {m.runIds && m.runIds.length > 0 && (
                  <button
                    className="receipt-card"
                    onClick={() =>
                      onInspectReceipt(
                        WATER_RECEIPTS[m.runIds![0]] || {
                          id: m.runIds![0],
                          tool: "invntr local run",
                          title: `${m.runIds!.join(", ")} · recorded in journal`,
                          summary: "Click Replay Run Now to verify bit-for-bit in Seatbelt/Landlock.",
                          gate: "Admitted local instrument",
                          lineage: m.runIds!.join(" -> "),
                          units: "Kernel unit-checked",
                          hash: "Recorded in lab/journal.jsonl",
                          readingKey: "runs_recorded",
                          readingVal: `${m.runIds!.length} run(s)`,
                        }
                      )
                    }
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <span className="mono" style={{ fontSize: 11, fontWeight: 700 }}>
                        {m.runIds.join(", ")}
                      </span>
                      <span className="tag ok">CHECKED · SANDBOX</span>
                    </div>
                  </button>
                )}
                {m.externalMcps && m.externalMcps.length > 0 && (
                  <div
                    className="mono"
                    style={{
                      padding: "6px 10px",
                      fontSize: 10,
                      background: "var(--warn-bg)",
                      border: "1px solid var(--warn)",
                      color: "var(--warn)",
                      display: "flex",
                      justifyContent: "space-between",
                    }}
                  >
                    <span>External MCP available: {m.externalMcps.join(", ")}</span>
                    <strong>EXTERNAL · MCP</strong>
                  </div>
                )}
              </div>
            )
          )}

          {activeThread?.status === "running" && (
            <div className="stress-card">
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span className="mono" style={{ fontSize: 10, fontWeight: 700, color: "var(--warn)" }}>
                  {activeThread.agent.toUpperCase()} · STREAMING LIVE
                </span>
                <span className="mono" style={{ fontSize: 10, color: "var(--warn)" }}>
                  MCP connected
                </span>
              </div>
              <div className="mono" style={{ fontSize: 12, whiteSpace: "pre-wrap" }}>
                {activeThread.streamBuffer || "Thinking and querying local Invntr lab tools…"}
              </div>
            </div>
          )}
        </div>

        <div className="composer">
          <input
            className="composer-input"
            value={draft}
            disabled={activeThread?.status === "running"}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && handleSend()}
            placeholder="Ask Claude or Gemini to test a change in this thread…"
          />
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <div style={{ display: "flex", gap: 6 }}>
              {(["Claude", "Gemini"] as const).map((m) => (
                <button
                  key={m}
                  type="button"
                  className={`btn ${composerAgent === m ? "primary" : ""}`}
                  style={{ padding: "4px 9px", fontSize: 11 }}
                  onClick={() => setComposerAgent(m)}
                >
                  {m}
                </button>
              ))}
              <span className="tag muted">MCP · 107 tools</span>
            </div>
            <button
              className="btn primary"
              disabled={activeThread?.status === "running"}
              onClick={handleSend}
            >
              {activeThread?.status === "running" ? "Streaming…" : "Test Idea"}
            </button>
          </div>
        </div>
      </section>

      {/* RIGHT LIVE LAB CANVAS */}
      <section className="canvas-col">
        <div className="pane-header">
          <div className="tabs">
            <button className="tab-btn active">Live Model</button>
            <button className="tab-btn" onClick={onOpenCompare}>Compare Ideas</button>
            <button className="tab-btn" onClick={onSpawnStressTest}>Stress Report</button>
            <button className="tab-btn">Parts &amp; Plans</button>
          </div>
          <span className="mono" style={{ fontSize: 10, color: "var(--ok)" }}>
            CLICK ANY CARD TO VERIFY
          </span>
        </div>

        <div className="scope-box">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span className="mono" style={{ fontSize: 11, color: "var(--scope-dim)" }}>
              SOLAR WATER BOX · {viewMode.toUpperCase()} (r0412 + r0419)
            </span>
            <div style={{ display: "flex" }}>
              {(["cutaway", "3d", "cycle"] as const).map((m) => (
                <button
                  key={m}
                  className="mono"
                  onClick={() => handleSwitchView(m)}
                  style={{
                    fontSize: 10,
                    padding: "4px 9px",
                    border: "1px solid rgba(226,211,206,0.22)",
                    background: viewMode === m ? "#7C2D32" : "#171523",
                    color: viewMode === m ? "#F6EEEB" : "#E2D3CE",
                  }}
                >
                  {m === "cutaway" ? "Cutaway" : m === "3d" ? "3D Box" : "Day / Night"}
                </button>
              ))}
            </div>
          </div>

          {viewMode === "3d" ? (
            sceneGlb ? (
              <GlbViewer glbBase64={sceneGlb.data} label={`${sceneGlb.runId} · scene.glb`} />
            ) : (
              <div
                className="mono"
                style={{
                  height: 265,
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "center",
                  textAlign: "center",
                  padding: 24,
                  fontSize: 12,
                  color: "var(--scope-dim)",
                  border: "1px dashed rgba(226,211,206,0.25)",
                }}
              >
                {sceneMsg || "Loading 3D scene…"}
              </div>
            )
          ) : (
          <svg viewBox="0 0 620 265" style={{ width: "100%", height: 265, display: "block" }}>
            <path
              d="M10 46 H610 M10 110 H610 M10 174 H610 M10 238 H610 M120 8 V256 M240 8 V256 M360 8 V256 M480 8 V256"
              stroke="rgba(226,211,206,0.09)"
              strokeWidth="1"
            />
            <path
              d="M210 18 L242 62 M278 18 L310 62 M346 18 L378 62"
              stroke="#E5B36E"
              strokeWidth="1.6"
              strokeDasharray="5 4"
            />
            <path
              d="M136 92 L492 60 V244 H136 Z"
              fill="#161424"
              stroke="rgba(226,211,206,0.55)"
              strokeWidth="1.6"
            />
            <path d="M136 92 L492 60" stroke="#E5B36E" strokeWidth="3" />
            <rect x="162" y="122" width="304" height="28" fill="#7C2D32" stroke="#C57B71" strokeWidth="1.4" />
            <path
              d="M234 154 V180 M314 154 V180 M394 154 V180"
              stroke="#66C792"
              strokeWidth="1.5"
              strokeDasharray="4 3"
            />
            <rect x="162" y="184" width="304" height="10" fill="#A6929A" stroke="#E2D3CE" strokeWidth="1.2" />
            <rect x="162" y="208" width="304" height="26" fill="#162B22" stroke="#66C792" strokeWidth="1.4" />

            <text x="196" y="14" fill="#E5B36E" fontFamily="Spline Sans Mono, monospace" fontSize="10" fontWeight="600">
              Sunlight · heats lid to {metrics.maxTempC} C
            </text>
            <text x="172" y="114" fill="#C57B71" fontFamily="Spline Sans Mono, monospace" fontSize="10">
              Salt-gel sponge · traps night air moisture ({params.humidityPct}% RH)
            </text>
            <text x="172" y="225" fill="#66C792" fontFamily="Spline Sans Mono, monospace" fontSize="10" fontWeight="600">
              Clean water tank · {metrics.yieldL} L/day collected
            </text>
            <text x="168" y="259" fill="#E2D3CE" fontFamily="Spline Sans Mono, monospace" fontSize="10">
              {params.widthCm} x 40 cm backyard box · hardware-store parts (${metrics.costUsd})
            </text>
          </svg>
          )}

          <div style={{ display: "flex", justifyContent: "space-between", fontSize: 10 }} className="mono">
            <span style={{ color: "#66C792" }}>
              ● LIVE · {metrics.yieldL} L/day · ${metrics.costUsd} parts · 0 W electricity
            </span>
            <span style={{ color: "#C57B71" }}>
              {isModified ? "AUTO-FORKED BRANCH ACTIVE" : "MATCHES AI BASELINE"}
            </span>
          </div>
        </div>

        <div className="tinker-strip">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span className="eyebrow">Tinker Live · Real Sandbox Physics</span>
              {sandboxBusy ? (
                <span className="tag warn">SOLVING…</span>
              ) : sandboxRes?.ok && sandboxRes.run_id ? (
                <button
                  className="tag ok"
                  style={{ border: "none" }}
                  onClick={() =>
                    onInspectReceipt({
                      id: sandboxRes.run_id,
                      tool: "heat_exchanger",
                      title: `${sandboxRes.run_id} · heat_exchanger (live slider)`,
                      summary: `Condenser Q = ${sandboxRes.q_w.toFixed(1)} W · eff ${(sandboxRes.effectiveness * 100).toFixed(1)}% · ${sandboxRes.yield_l_day} L/day`,
                      gate: "heat_exchanger 0.1.0 · 12/12 known answers passed",
                      lineage: `slider(${params.widthCm}cm, ${params.humidityPct}%, ${params.sunHours}h) -> ${sandboxRes.run_id}`,
                      units: "SI units checked (m2, W/m2/K, K, W/K)",
                      hash: `Recorded in lab/journal.jsonl (${(sandboxRes.duration_s * 1000).toFixed(0)} ms)`,
                      readingKey: "condenser_Q_W",
                      readingVal: `${sandboxRes.q_w.toFixed(1)} W`,
                    })
                  }
                >
                  CHECKED · SANDBOX · {sandboxRes.run_id} ({Math.round(sandboxRes.duration_s * 1000)}ms)
                </button>
              ) : (
                <span className="tag muted">PREVIEW</span>
              )}
            </div>
            <button
              className="btn"
              style={{ padding: "3px 8px", fontSize: 11 }}
              onClick={() => setParams(DEFAULT_PARAMS)}
            >
              Reset to Idea A
            </button>
          </div>
          <div className="sliders-grid">
            <div className="slider-item">
              <div className="slider-top">
                <strong>Box width</strong>
                <span className="mono">
                  <span style={{ color: "var(--ok)", marginRight: 6 }}>{metrics.yieldL} L/day</span>
                  <strong>{params.widthCm} cm</strong>
                </span>
              </div>
              <input
                className="slider-input"
                type="range"
                min={35}
                max={95}
                step={5}
                value={params.widthCm}
                onChange={(e) => setParams({ ...params, widthCm: Number(e.target.value) })}
              />
            </div>

            <div className="slider-item">
              <div className="slider-top">
                <strong>Air humidity</strong>
                <span className="mono">
                  <span style={{ color: "var(--muted)", marginRight: 6 }}>
                    {params.humidityPct < 30 ? "Dry desert air" : "Moderate air"}
                  </span>
                  <strong>{params.humidityPct}%</strong>
                </span>
              </div>
              <input
                className="slider-input"
                type="range"
                min={10}
                max={70}
                step={5}
                value={params.humidityPct}
                onChange={(e) => setParams({ ...params, humidityPct: Number(e.target.value) })}
              />
            </div>

            <div className="slider-item">
              <div className="slider-top">
                <strong>Daily sunlight</strong>
                <span className="mono">
                  <span style={{ color: "var(--muted)", marginRight: 6 }}>
                    {params.sunHours >= 6 ? "Clear sky" : "Cloudy"}
                  </span>
                  <strong>{params.sunHours.toFixed(1)} hrs</strong>
                </span>
              </div>
              <input
                className="slider-input"
                type="range"
                min={3}
                max={11}
                step={0.5}
                value={params.sunHours}
                onChange={(e) => setParams({ ...params, sunHours: Number(e.target.value) })}
              />
            </div>

            <div className="slider-item">
              <div className="slider-top">
                <strong>Parts cost</strong>
                <span className="mono">
                  <span style={{ color: metrics.costUsd <= 150 ? "var(--ok)" : "var(--bad)", marginRight: 6 }}>
                    {metrics.costUsd <= 150 ? "Under $150" : "Over $150"}
                  </span>
                  <strong>${metrics.costUsd}</strong>
                </span>
              </div>
              <div style={{ height: 6, background: "var(--line)", marginTop: 6 }}>
                <div
                  style={{
                    height: "100%",
                    width: `${Math.min(100, (metrics.costUsd / 220) * 100)}%`,
                    background: metrics.costUsd <= 150 ? "var(--ok)" : "var(--bad)",
                  }}
                />
              </div>
            </div>
          </div>
        </div>

        <div className="bottom-split">
          <div className="rules-pane">
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <span className="eyebrow">Must-Pass Rules</span>
              <span className={`tag ${passCount === 4 ? "ok" : "warn"}`}>
                {passCount} / 4 PASS
              </span>
            </div>
            <div className="rules-table">
              {rules.map((r) => (
                <div key={r.id} className="rule-row">
                  <span>
                    <strong className="mono" style={{ color: "var(--muted)", marginRight: 8 }}>
                      {r.id}
                    </strong>
                    {r.name}
                  </span>
                  <span style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
                    <strong className="mono">{r.val}</strong>
                    <span className={`tag ${r.ok ? "ok" : "bad"}`}>{r.ok ? "PASS" : "FAIL"}</span>
                  </span>
                </div>
              ))}
            </div>
          </div>

          <div className="reality-pane">
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              <span className="eyebrow">Build &amp; Test in Real Life</span>
              <input
                ref={csvInputRef}
                type="file"
                accept=".csv,text/csv"
                style={{ display: "none" }}
                onChange={(e) => handleCsvFile(e.target.files?.[0])}
              />
              <button
                type="button"
                className="dropzone"
                onClick={() => csvInputRef.current?.click()}
                onDragOver={(e) => e.preventDefault()}
                onDrop={(e) => {
                  e.preventDefault();
                  handleCsvFile(e.dataTransfer.files?.[0]);
                }}
              >
                {protoStats ? (
                  <>
                    <strong className="mono" style={{ fontSize: 11, color: "var(--ok)" }}>
                      Measured: {protoStats.mean} vs {metrics.yieldL}
                    </strong>
                    <span className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
                      {protoStats.file} ({protoStats.count} pts)
                    </span>
                  </>
                ) : (
                  <>
                    <strong style={{ fontSize: 12 }}>Drop or pick test CSV</strong>
                    <span className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
                      Compare with your prototype
                    </span>
                  </>
                )}
              </button>
              {exportMsg && (
                <div className="mono" style={{ fontSize: 10, color: "var(--ok)", wordBreak: "break-all" }}>
                  {exportMsg}
                </div>
              )}
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              <button className="btn primary full" onClick={handleExportPacket}>
                Get Build Plans (BOM)
              </button>
              <button className="btn full" onClick={() => handleSwitchView("3d")}>
                View Live 3D Scene
              </button>
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}
