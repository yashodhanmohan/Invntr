import { useState } from "react";
import type { ReceiptInfo } from "../data/inventions";
import { runReplay, type ReplayResult } from "../lib/invntr";

interface Props {
  receipt: ReceiptInfo;
  onClose: () => void;
}

export function ReceiptModal({ receipt, onClose }: Props) {
  const [replaying, setReplaying] = useState(false);
  const [result, setResult] = useState<ReplayResult | null>(null);

  const handleReplay = async () => {
    setReplaying(true);
    try {
      const res = await runReplay(receipt.id);
      setResult(res);
    } finally {
      setReplaying(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal-card" onClick={(e) => e.stopPropagation()}>
        <div className="pane-header">
          <span className="mono" style={{ fontSize: 11, fontWeight: 700 }}>
            RECEIPT · {receipt.title}
          </span>
          <span className="tag ok">VERIFIED</span>
        </div>

        <div style={{ padding: 16, display: "flex", flexDirection: "column", gap: 12 }}>
          <div
            style={{
              padding: 12,
              background: "var(--raise)",
              border: "1px solid var(--line)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "baseline",
            }}
          >
            <span className="mono" style={{ fontSize: 12, color: "var(--muted)" }}>
              {receipt.readingKey}
            </span>
            <strong className="mono" style={{ fontSize: 20 }}>
              {receipt.readingVal}
            </strong>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: 7, fontSize: 12 }}>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--muted)" }}>Lineage</span>
              <span className="mono">{receipt.lineage}</span>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--muted)" }}>Units</span>
              <span className="mono" style={{ color: "var(--ok)", fontWeight: 600 }}>
                {receipt.units}
              </span>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--muted)" }}>Admission gate</span>
              <span className="mono">{receipt.gate}</span>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between" }}>
              <span style={{ color: "var(--muted)" }}>Fingerprint</span>
              <span className="mono" style={{ color: "var(--muted)" }}>{receipt.hash}</span>
            </div>
          </div>

          <div className="code-strip">$ invntr replay {receipt.id} --strict</div>

          {result && (
            <div
              className="mono"
              style={{
                padding: 10,
                fontSize: 11,
                background: result.ok ? "var(--ok-bg)" : "var(--bad-bg)",
                color: result.ok ? "var(--ok)" : "var(--bad)",
              }}
            >
              {result.ok ? result.stdout : result.stderr}
            </div>
          )}

          <div style={{ display: "flex", gap: 8, marginTop: 4 }}>
            <button className="btn primary" style={{ flex: 1 }} onClick={handleReplay} disabled={replaying}>
              {replaying ? "Replaying in Sandbox…" : "Replay Run Now"}
            </button>
            <button className="btn" onClick={onClose}>
              Close
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
