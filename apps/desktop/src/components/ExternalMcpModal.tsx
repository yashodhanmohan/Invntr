import { useEffect, useState } from "react";
import {
  getExternalMcps,
  saveExternalMcps,
  type ExternalMcpServer,
} from "../lib/invntr";

interface Props {
  onClose: () => void;
  onSaved: () => void;
}

const PRESETS: ExternalMcpServer[] = [
  {
    name: "freecad",
    command: "uvx",
    args: ["freecad-mcp"],
    enabled: false,
    note: "External CAD geometry & STEP previews",
  },
  {
    name: "kicad",
    command: "uvx",
    args: ["kicad-mcp"],
    enabled: false,
    note: "External PCB layout & schematics",
  },
  {
    name: "solidcraft",
    command: "solidcraft-mcp",
    args: [],
    enabled: false,
    note: "Parametric 3D CAD modelling",
  },
  {
    name: "calculix",
    command: "python3",
    args: ["-m", "calculix_mcp"],
    enabled: false,
    note: "External nonlinear FEA solver",
  },
];

export function ExternalMcpModal({ onClose, onSaved }: Props) {
  const [servers, setServers] = useState<ExternalMcpServer[]>([]);
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    getExternalMcps().then((loaded) => {
      setServers(loaded.length > 0 ? loaded : PRESETS);
    });
  }, []);

  const toggle = (idx: number) => {
    setServers((prev) =>
      prev.map((s, i) => (i === idx ? { ...s, enabled: !s.enabled } : s))
    );
  };

  const remove = (idx: number) => {
    setServers((prev) => prev.filter((_, i) => i !== idx));
  };

  const addCustom = () => {
    if (!name.trim() || !command.trim()) return;
    setServers((prev) => [
      ...prev,
      {
        name: name.trim(),
        command: command.trim(),
        args: argsText.trim() ? argsText.trim().split(/\s+/) : [],
        enabled: true,
        note: "Custom external MCP tool",
      },
    ]);
    setName("");
    setCommand("");
    setArgsText("");
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await saveExternalMcps(servers);
      onSaved();
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal-card" style={{ width: 600 }} onClick={(e) => e.stopPropagation()}>
        <div className="pane-header">
          <span className="mono" style={{ fontSize: 11, fontWeight: 700 }}>
            EXTERNAL CAD / CAE TOOLS (MCP HOST)
          </span>
          <span className="tag warn">EXTERNAL · MCP</span>
        </div>

        <div style={{ padding: 16, display: "flex", flexDirection: "column", gap: 12 }}>
          <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5 }}>
            Plug external CAD or CAE MCP servers into Invntr so your AI can build previews or run
            heavy solvers without leaving this window. Trust stays strict:{" "}
            <span className="tag ok">CHECKED · SANDBOX</span> is always separate from{" "}
            <span className="tag warn">EXTERNAL · MCP</span>.
          </div>

          <div className="rules-table">
            {servers.map((s, idx) => (
              <div key={s.name + idx} className="rule-row">
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <strong className="mono">{s.name}</strong>
                    <span className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
                      {s.command} {s.args.join(" ")}
                    </span>
                  </div>
                  <span style={{ fontSize: 11, color: "var(--muted)" }}>{s.note}</span>
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  <button
                    className={`btn ${s.enabled ? "primary" : ""}`}
                    style={{ padding: "3px 9px", fontSize: 11 }}
                    onClick={() => toggle(idx)}
                  >
                    {s.enabled ? "Enabled" : "Off"}
                  </button>
                  <button
                    className="btn"
                    style={{ padding: "3px 7px", fontSize: 11 }}
                    onClick={() => remove(idx)}
                  >
                    x
                  </button>
                </div>
              </div>
            ))}
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <span className="eyebrow">Add Custom MCP Server</span>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1.2fr auto", gap: 6 }}>
              <input
                className="composer-input mono"
                placeholder="name (e.g. abaqus)"
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
              <input
                className="composer-input mono"
                placeholder="command"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
              />
              <input
                className="composer-input mono"
                placeholder="args (space-separated)"
                value={argsText}
                onChange={(e) => setArgsText(e.target.value)}
              />
              <button className="btn" onClick={addCustom}>
                + Add
              </button>
            </div>
          </div>

          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 4 }}>
            <button className="btn" onClick={onClose}>
              Cancel
            </button>
            <button className="btn primary" disabled={saving} onClick={handleSave}>
              {saving ? "Saving…" : "Save MCP Config"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
