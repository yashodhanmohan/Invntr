interface Props {
  onNewInvention: () => void;
  onOpenWinner: () => void;
}

const MATRIX = [
  { rule: "Water per day (target >= 5 L)", a: ["5.4 L", "ok"], b: ["1.1 L", "bad"], c: ["6.2 L*", "warn"] },
  { rule: "Parts cost (target <= $150)", a: ["$128", "ok"], b: ["$194", "bad"], c: ["$64", "ok"] },
  { rule: "Wall power (target 0 W)", a: ["0 W", "ok"], b: ["85 W", "bad"], c: ["0 W", "ok"] },
  { rule: "Works in calm 25% dry air", a: ["Yes", "ok"], b: ["Weak", "bad"], c: ["No (needs fog)", "bad"] },
  { rule: "Weekend DIY build time", a: ["4 hrs", "ok"], b: ["6 hrs", "muted"], c: ["2 hrs", "ok"] },
] as const;

export function CompareView({ onNewInvention, onOpenWinner }: Props) {
  return (
    <div className="workspace">
      <aside className="rail">
        <div className="rail-top">
          <div className="rail-cta">
            <button className="btn full" onClick={onNewInvention}>
              + New Invention
            </button>
          </div>
          <div className="rail-section">
            <div className="eyebrow">Comparing in Project</div>
            <div style={{ fontSize: 14, fontWeight: 700, marginBottom: 4 }}>Water From Thin Air</div>
            <button className="rail-item" onClick={onOpenWinner}>
              <div className="rail-item-title"><span className="dot ok" />Idea A · Solar Sponge Box</div>
              <div className="rail-item-sub">Claude · 4/4 PASS · 5.4 L/day</div>
            </button>
            <div className="rail-item">
              <div className="rail-item-title"><span className="dot bad" />Idea B · Cold Metal Plate</div>
              <div className="rail-item-sub">Gemini · Failed (1.1 L/day)</div>
            </div>
            <div className="rail-item">
              <div className="rail-item-title"><span className="dot warn" />Idea C · Wind Fog Net</div>
              <div className="rail-item-sub">GPT · 3/4 PASS · needs breeze</div>
            </div>
          </div>
        </div>
        <div className="rail-footer">
          <div className="mono" style={{ fontSize: 10, fontWeight: 700, color: "var(--ok)" }}>
            ALL 3 TESTED ON SAME RULES
          </div>
          <div className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
            25% humidity · 7.5h sun · $150 cap
          </div>
        </div>
      </aside>

      <main className="compare-stage">
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12 }}>
          <div>
            <h2 style={{ margin: 0, fontSize: 22 }}>3 competing ideas tested side by side</h2>
            <div style={{ fontSize: 13, color: "var(--muted)", marginTop: 3 }}>
              Same weather, same $150 budget, same physics lab. Pick the winner to tinker or build.
            </div>
          </div>
          <span className="tag ok" style={{ padding: "6px 10px", fontSize: 11 }}>
            RECOMMENDED: IDEA A · SOLAR SPONGE BOX
          </span>
        </div>

        <div className="compare-cards">
          {/* Idea A */}
          <div className="idea-card winner">
            <div className="pane-header" style={{ height: "auto", padding: "10px 14px" }}>
              <div>
                <div className="mono" style={{ fontSize: 10, fontWeight: 700, color: "var(--act)" }}>
                  IDEA A · CLAUDE · WINNER
                </div>
                <div style={{ fontSize: 16, fontWeight: 700 }}>Solar Sponge Box</div>
              </div>
              <span className="tag ok">4/4 PASS</span>
            </div>
            <div style={{ padding: 14, display: "flex", flexDirection: "column", gap: 12, flex: 1, justifyContent: "space-between" }}>
              <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5 }}>
                Best all-rounder. Works in dry desert air with zero electricity, built from
                hardware-store glass and foam.
              </div>
              <button className="btn primary full" onClick={onOpenWinner}>
                Open &amp; Tinker
              </button>
            </div>
          </div>

          {/* Idea B */}
          <div className="idea-card">
            <div className="pane-header" style={{ height: "auto", padding: "10px 14px" }}>
              <div>
                <div className="mono" style={{ fontSize: 10, fontWeight: 700, color: "var(--muted)" }}>
                  IDEA B · GEMINI
                </div>
                <div style={{ fontSize: 16, fontWeight: 700 }}>Cold Metal Plate</div>
              </div>
              <span className="tag bad">1/4 PASS</span>
            </div>
            <div style={{ padding: 14, display: "flex", flexDirection: "column", gap: 12, flex: 1, justifyContent: "space-between" }}>
              <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5 }}>
                Chills a metal plate below dew point. Too power-hungry in dry air (85 W) and blows
                past the $150 budget.
              </div>
              <button className="btn full" onClick={onOpenWinner}>
                Inspect Why It Failed
              </button>
            </div>
          </div>

          {/* Idea C */}
          <div className="idea-card">
            <div className="pane-header" style={{ height: "auto", padding: "10px 14px" }}>
              <div>
                <div className="mono" style={{ fontSize: 10, fontWeight: 700, color: "var(--muted)" }}>
                  IDEA C · GPT
                </div>
                <div style={{ fontSize: 16, fontWeight: 700 }}>Wind Fog Net</div>
              </div>
              <span className="tag warn">3/4 PASS</span>
            </div>
            <div style={{ padding: 14, display: "flex", flexDirection: "column", gap: 12, flex: 1, justifyContent: "space-between" }}>
              <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5 }}>
                Super cheap ($64) and easy to build, but fails completely in dry inland air without
                coastal fog or wind.
              </div>
              <button className="btn full" onClick={onOpenWinner}>
                Fork for Coastal Use
              </button>
            </div>
          </div>
        </div>

        <div className="matrix">
          <div className="matrix-row head">
            <span>MUST-PASS RULE</span>
            <span style={{ color: "var(--act)" }}>IDEA A · SPONGE</span>
            <span>IDEA B · COLD PLATE</span>
            <span>IDEA C · FOG NET</span>
          </div>
          {MATRIX.map((row) => (
            <div key={row.rule} className="matrix-row">
              <span>{row.rule}</span>
              <span><span className={`tag ${row.a[1]}`}>{row.a[0]}</span></span>
              <span><span className={`tag ${row.b[1]}`}>{row.b[0]}</span></span>
              <span><span className={`tag ${row.c[1]}`}>{row.c[0]}</span></span>
            </div>
          ))}
        </div>
      </main>
    </div>
  );
}
