import { useState } from "react";
import { STARTERS, type StarterInvention } from "../data/inventions";

interface Props {
  onLaunch: (title: string, prompt: string, rivalIdeas: boolean, stressTest: boolean) => void;
  onOpenExisting: (title: string) => void;
}

export function StartScreen({ onLaunch, onOpenExisting }: Props) {
  const [prompt, setPrompt] = useState("");
  const [rivalIdeas, setRivalIdeas] = useState(true);
  const [stressTest, setStressTest] = useState(true);

  const handleStart = () => {
    const text = prompt.trim() || STARTERS[0].prompt;
    const title = prompt.trim() ? prompt.trim().slice(0, 32) : STARTERS[0].title;
    onLaunch(title, text, rivalIdeas, stressTest);
  };

  const handleStarter = (s: StarterInvention) => {
    onLaunch(s.title, s.prompt, rivalIdeas, stressTest);
  };

  return (
    <div className="workspace">
      <aside className="rail">
        <div className="rail-top">
          <div className="rail-cta">
            <button className="btn primary full" onClick={handleStart}>
              + New Invention
            </button>
          </div>
          <div className="rail-section">
            <div className="eyebrow">Recent Projects</div>
            <button className="rail-item" onClick={() => onOpenExisting("Water From Thin Air")}>
              <div className="rail-item-title">Water From Thin Air</div>
              <div className="rail-item-sub">4/4 PASS · 5.4 L/day</div>
            </button>
            <button className="rail-item" onClick={() => onOpenExisting("Cool My Room (Zero Power)")}>
              <div className="rail-item-title">Cool My Room (Zero Power)</div>
              <div className="rail-item-sub">4/4 PASS · -7 C drop</div>
            </button>
            <button className="rail-item" onClick={() => onOpenExisting("Pocket Camping Wind Charger")}>
              <div className="rail-item-title">Pocket Camping Wind Charger</div>
              <div className="rail-item-sub">3/4 PASS · 2 hrs</div>
            </button>
          </div>
        </div>
        <div className="rail-footer">
          <div className="mono" style={{ fontSize: 10, fontWeight: 600 }}>AI LAB TEAM</div>
          <div className="mono" style={{ fontSize: 10, color: "var(--ok)" }}>
            ● Claude · Gemini · GPT ready
          </div>
          <div className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
            Runs offline in local sandbox
          </div>
        </div>
      </aside>

      <main className="start-stage">
        <div className="hero-block">
          <div className="hero-eyebrow">YOUR PERSONAL PHYSICS &amp; ENGINEERING LAB</div>
          <h1 className="hero-title">What do you want to invent today?</h1>
          <p className="hero-sub">
            Describe an idea in plain English. Your AI lab team tests rival designs with real
            physics — no guesswork, no hidden math.
          </p>

          <div className="prompt-box">
            <textarea
              className="prompt-textarea"
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
              placeholder='e.g. "Build a backyard box that pulls 5 litres of drinking water a day from dry air using only sunlight, under $150…"'
            />
            <div className="prompt-bar">
              <div style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className={`toggle-chip ${rivalIdeas ? "on" : ""}`}
                  onClick={() => setRivalIdeas((v) => !v)}
                >
                  <span className={`dot ${rivalIdeas ? "act" : "muted"}`} />
                  Test 3 rival ideas at once
                </button>
                <button
                  type="button"
                  className={`toggle-chip ${stressTest ? "on" : ""}`}
                  onClick={() => setStressTest((v) => !v)}
                >
                  <span className={`dot ${stressTest ? "warn" : "muted"}`} />
                  Auto stress-test winner
                </button>
              </div>
              <button type="button" className="btn primary" style={{ padding: "8px 20px", fontSize: 14 }} onClick={handleStart}>
                Start Inventing
              </button>
            </div>
          </div>
        </div>

        <div className="starters-wrap">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <div className="eyebrow">Or click a starter invention to try right now</div>
            <div className="mono" style={{ fontSize: 10, color: "var(--muted)" }}>
              Every starter runs real checked physics in under 60 sec
            </div>
          </div>
          <div className="starters-grid">
            {STARTERS.map((s) => (
              <button key={s.id} className="starter-card" onClick={() => handleStarter(s)}>
                <div className="starter-tag">{s.tag}</div>
                <div className="starter-title">{s.title}</div>
                <div className="starter-desc">{s.desc}</div>
              </button>
            ))}
          </div>
        </div>
      </main>
    </div>
  );
}
