import { useEffect, useMemo, useState } from "react";
import {
  admitInstrument,
  listInstruments,
  readJournal,
  readRunScene,
  runInstrument,
  runReplay,
  type InstrumentSummary,
  type JournalRecord,
  type LabStatus,
} from "../lib/invntr";
import { GlbViewer } from "./GlbViewer";

interface Props {
  lab: LabStatus | null;
  onRefreshLab: () => void;
}

export function LocalLabView({ lab, onRefreshLab }: Props) {
  const [instruments, setInstruments] = useState<InstrumentSummary[]>([]);
  const [journal, setJournal] = useState<JournalRecord[]>([]);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<InstrumentSummary | null>(null);
  const [argsText, setArgsText] = useState("");
  const [busy, setBusy] = useState(false);
  const [sceneGlb, setSceneGlb] = useState<{ runId: string; data: string } | null>(null);
  const [consoleOut, setConsoleOut] = useState<string>(
    "Select any instrument on the left to admit its known-answer tests or run it inside the local OS sandbox."
  );

  const reload = async () => {
    const [insts, runs] = await Promise.all([listInstruments(), readJournal(40)]);
    setInstruments(insts);
    setJournal(runs);
    if (!selected && insts.length > 0) {
      setSelected(insts[0]);
    }
    onRefreshLab();
  };

  useEffect(() => {
    reload();
  }, []);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return instruments;
    return instruments.filter(
      (i) =>
        i.name.toLowerCase().includes(q) ||
        i.summary.toLowerCase().includes(q)
    );
  }, [instruments, query]);

  const handleAdmit = async (name: string) => {
    setBusy(true);
    setConsoleOut(`$ invntr admit ${name}\nRunning known-answer tests in sandbox…`);
    try {
      const res = await admitInstrument(name);
      setConsoleOut(
        `$ invntr admit ${name}\n${res.ok ? "[ADMITTED]" : "[FAILED]"}\n${res.stdout}${res.stderr ? "\n" + res.stderr : ""}`
      );
      await reload();
    } finally {
      setBusy(false);
    }
  };

  const handleRun = async (name: string) => {
    setBusy(true);
    const args = argsText
      .trim()
      .split(/\s+/)
      .filter(Boolean);
    setConsoleOut(`$ invntr run ${name} ${args.join(" ")}\nRunning in sandbox…`);
    try {
      const res = await runInstrument(name, args);
      setConsoleOut(
        `$ invntr run ${name} ${args.join(" ")}\n${res.ok ? "[OK]" : "[ERROR]"}\n${res.stdout}${res.stderr ? "\n" + res.stderr : ""}`
      );
      await reload();
    } finally {
      setBusy(false);
    }
  };

  const handleReplay = async (runId: string) => {
    setBusy(true);
    setConsoleOut(`$ invntr replay ${runId}\nReplaying in sandbox…`);
    try {
      const res = await runReplay(runId);
      setConsoleOut(
        `$ invntr replay ${runId}\n${res.ok ? "[MATCH]" : "[MISMATCH / ERROR]"}\n${res.stdout}${res.stderr ? "\n" + res.stderr : ""}`
      );
    } finally {
      setBusy(false);
    }
  };

  const handleView3D = async (runId: string) => {
    setBusy(true);
    try {
      const res = await readRunScene(runId);
      if (res.ok && res.glb_base64) {
        setSceneGlb({ runId, data: res.glb_base64 });
      } else {
        setConsoleOut(`$ invntr file ${runId} scene.glb\n${res.error}`);
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="workspace">
      {/* LEFT: Instrument Catalog */}
      <aside className="rail" style={{ width: 320, minWidth: 320 }}>
        <div className="rail-cta" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span className="eyebrow">Local Instruments ({instruments.length})</span>
            <button className="btn" style={{ padding: "3px 8px", fontSize: 11 }} onClick={reload}>
              Refresh
            </button>
          </div>
          <input
            className="composer-input"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search instruments (e.g. beam, acoustics, heat)…"
          />
        </div>

        <div className="rail-top">
          <div className="rail-section">
            {filtered.map((inst) => {
              const admitted = inst.admission.toLowerCase().includes("admitted") && !inst.admission.toLowerCase().includes("not");
              return (
                <button
                  key={inst.name}
                  className={`rail-item ${selected?.name === inst.name ? "active" : ""}`}
                  onClick={() => setSelected(inst)}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", width: "100%" }}>
                    <span className="rail-item-title">
                      <span className={`dot ${admitted ? "ok" : "muted"}`} />
                      {inst.name}
                    </span>
                    <span className={`tag ${admitted ? "ok" : "muted"}`}>
                      {admitted ? "READY" : "GATE"}
                    </span>
                  </div>
                  <div className="rail-item-sub" style={{ whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                    {inst.summary || "Checked physics instrument"}
                  </div>
                </button>
              );
            })}
          </div>
        </div>

        <div className="rail-footer">
          <div className="mono" style={{ fontSize: 10, color: lab?.binary_found ? "var(--ok)" : "var(--warn)", fontWeight: 700 }}>
            {lab?.binary_found ? `● KERNEL READY · ${lab.sandbox}` : "● KERNEL NOT FOUND"}
          </div>
          <div className="mono" style={{ fontSize: 10, color: "var(--muted)", overflow: "hidden", textOverflow: "ellipsis" }}>
            {lab?.lab_path || "./lab"}
          </div>
        </div>
      </aside>

      {/* CENTER: Instrument Runner + Sandbox Console */}
      <section className="thread-col" style={{ flex: 1, width: "auto" }}>
        <div className="pane-header">
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <strong>{selected ? `${selected.name} (${selected.version})` : "Local Lab Runner"}</strong>
            {selected && (
              <span className={`tag ${selected.admission === "admitted" ? "ok" : "warn"}`}>
                {selected.admission.toUpperCase()}
              </span>
            )}
          </div>
          {selected && (
            <button
              className="btn primary"
              disabled={busy}
              onClick={() => handleAdmit(selected.name)}
            >
              {busy ? "Working…" : "Admit Known Answers"}
            </button>
          )}
        </div>

        <div className="thread-stream">
          {selected && (
            <div className="msg-user">
              <div className="eyebrow">About {selected.name}</div>
              <div style={{ fontSize: 13 }}>{selected.summary}</div>
            </div>
          )}

          {selected && (
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              <div className="eyebrow">Run in Local OS Sandbox</div>
              <div style={{ display: "flex", gap: 8 }}>
                <input
                  className="composer-input mono"
                  value={argsText}
                  onChange={(e) => setArgsText(e.target.value)}
                  placeholder="Optional key=value inputs (e.g. length=1.5 P=2000)"
                />
                <button
                  className="btn primary"
                  disabled={busy}
                  onClick={() => handleRun(selected.name)}
                >
                  Run
                </button>
              </div>
            </div>
          )}

          {sceneGlb && (
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span className="eyebrow">3D Scene · {sceneGlb.runId}</span>
                <button className="btn" style={{ padding: "2px 8px", fontSize: 10 }} onClick={() => setSceneGlb(null)}>
                  Close 3D
                </button>
              </div>
              <GlbViewer glbBase64={sceneGlb.data} label={`${sceneGlb.runId} · scene.glb`} />
            </div>
          )}

          <div style={{ display: "flex", flexDirection: "column", gap: 8, flex: 1 }}>
            <div className="eyebrow">Sandbox Output</div>
            <pre
              className="code-strip"
              style={{
                flex: 1,
                minHeight: 280,
                margin: 0,
                whiteSpace: "pre-wrap",
                wordBreak: "break-word",
                lineHeight: 1.5,
              }}
            >
              {consoleOut}
            </pre>
          </div>
        </div>
      </section>

      {/* RIGHT: Live Journal Feed */}
      <section className="rail" style={{ width: 380, minWidth: 340, borderRight: "none", borderLeft: "1px solid var(--line)" }}>
        <div className="pane-header">
          <span className="eyebrow">Live Journal ({journal.length} runs)</span>
          <span className="tag ok">APPEND-ONLY</span>
        </div>

        <div className="rail-top">
          <div className="rail-section">
            {journal.length === 0 ? (
              <div className="msg-user">
                <div className="eyebrow">Empty Journal</div>
                <div style={{ fontSize: 12, color: "var(--muted)" }}>
                  No runs in <code>lab/journal.jsonl</code> yet. Click <strong>Admit Known Answers</strong> on any instrument to record your first real sandboxed run.
                </div>
              </div>
            ) : (
              journal.map((rec, idx) => {
                const rid = String(rec.id || `entry-${idx}`);
                const inst = String(rec.instrument || rec.kind || "record");
                const status = String(rec.status || "ok");
                const ok = status === "ok" || status === "passed" || status === "admitted";
                return (
                  <div key={rid + idx} className="rail-item">
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", width: "100%" }}>
                      <span className="rail-item-title">
                        <span className="mono" style={{ color: "var(--act)" }}>{rid}</span>
                        <span>{inst}</span>
                      </span>
                      <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                        <span className={`tag ${ok ? "ok" : "bad"}`}>{status.toUpperCase()}</span>
                        {rec.id && (
                          <>
                            <button
                              className="btn"
                              style={{ padding: "2px 7px", fontSize: 10 }}
                              disabled={busy}
                              onClick={() => handleView3D(String(rec.id))}
                            >
                              3D
                            </button>
                            <button
                              className="btn"
                              style={{ padding: "2px 7px", fontSize: 10 }}
                              disabled={busy}
                              onClick={() => handleReplay(String(rec.id))}
                            >
                              Replay
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                    <div className="rail-item-sub">
                      {rec.sandbox ? `${rec.sandbox}` : "local"}
                      {typeof rec.duration_s === "number" ? ` · ${rec.duration_s.toFixed(2)}s` : ""}
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
