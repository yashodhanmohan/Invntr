import { useCallback, useEffect, useState } from "react";
import { Seal } from "./components/Seal";
import { StartScreen } from "./components/StartScreen";
import { InventorView, type AgentThread } from "./components/InventorView";
import { CompareView } from "./components/CompareView";
import { LocalLabView } from "./components/LocalLabView";
import { ReceiptModal } from "./components/ReceiptModal";
import { ExternalMcpModal } from "./components/ExternalMcpModal";
import { STARTERS, type ReceiptInfo } from "./data/inventions";
import {
  getLabStatus,
  listenThreadEvents,
  startThreadRun,
  stopThreadRun,
  type LabStatus,
} from "./lib/invntr";

type Screen = "start" | "inventor" | "compare" | "lab";

function makeSeedThreads(prompt: string): AgentThread[] {
  return [
    {
      id: "idea-a",
      name: "Idea A · Solar Sponge Box",
      agent: "Claude",
      status: "done",
      subtitle: "4/4 PASS · 5.4 L/day",
      streamBuffer: "",
      messages: [
        { role: "user", text: prompt },
        {
          role: "agent",
          agent: "Claude",
          text: "A cold metal plate only gets 1.1 L/day in dry 25% air. Switching to a salt-gel sponge that drinks moisture at night and releases it under a solar glass lid hits 5.4 L/day.",
          runIds: ["r0412"],
        },
        {
          role: "agent",
          agent: "Claude",
          text: "Sized the glass lid, aluminum drip tray, and foam insulation from standard hardware-store parts. Total build cost is $128 and peak box heat stays safe at 78 C.",
          runIds: ["r0419"],
        },
      ],
    },
    {
      id: "idea-b",
      name: "Idea B · Rival Concept",
      agent: "Gemini",
      status: "idle",
      subtitle: "Ready for rival run",
      streamBuffer: "",
      messages: [
        { role: "user", text: prompt },
      ],
    },
  ];
}

export function App() {
  const [screen, setScreen] = useState<Screen>("start");
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  const [projectTitle, setProjectTitle] = useState(STARTERS[0].title);
  const [threads, setThreads] = useState<AgentThread[]>(() => makeSeedThreads(STARTERS[0].prompt));
  const [activeThreadId, setActiveThreadId] = useState("idea-a");
  const [receipt, setReceipt] = useState<ReceiptInfo | null>(null);
  const [showExtMcp, setShowExtMcp] = useState(false);
  const [lab, setLab] = useState<LabStatus | null>(null);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  const refreshLab = useCallback(() => {
    getLabStatus().then(setLab).catch(() => {});
  }, []);

  useEffect(() => {
    refreshLab();
  }, [refreshLab]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listenThreadEvents(
      (chunk) => {
        setThreads((prev) =>
          prev.map((t) =>
            t.id === chunk.thread_id
              ? { ...t, streamBuffer: t.streamBuffer + chunk.text }
              : t
          )
        );
      },
      (done) => {
        setThreads((prev) =>
          prev.map((t) => {
            if (t.id !== done.thread_id) return t;
            const body = (t.streamBuffer || done.error || "(No output)").trim();
            return {
              ...t,
              status: done.ok ? "done" : "error",
              subtitle: done.ok
                ? done.new_run_ids.length > 0
                  ? `${done.new_run_ids.length} run(s) checked`
                  : "Completed"
                : "Needs attention",
              streamBuffer: "",
              messages: [
                ...t.messages,
                {
                  role: "agent",
                  agent: t.agent,
                  text: body,
                  runIds: done.new_run_ids,
                  externalMcps: done.external_mcps_used,
                  error: !done.ok,
                },
              ],
            };
          })
        );
        refreshLab();
      }
    ).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [refreshLab]);

  const dispatchThread = useCallback(
    (threadId: string, agent: "Claude" | "Gemini", prompt: string, study: string) => {
      setThreads((prev) =>
        prev.map((t) =>
          t.id === threadId
            ? {
                ...t,
                agent,
                status: "running",
                streamBuffer: "",
                messages: [...t.messages, { role: "user", text: prompt }],
              }
            : t
        )
      );
      startThreadRun(threadId, agent, prompt, study).catch((err) => {
        setThreads((prev) =>
          prev.map((t) =>
            t.id === threadId
              ? {
                  ...t,
                  status: "error",
                  subtitle: "Launch failed",
                  messages: [
                    ...t.messages,
                    {
                      role: "agent",
                      agent,
                      text: String(err),
                      error: true,
                    },
                  ],
                }
              : t
          )
        );
      });
    },
    []
  );

  const handleLaunch = (
    title: string,
    prompt: string,
    rivalIdeas: boolean,
    stressTest: boolean
  ) => {
    setProjectTitle(title);
    const fresh: AgentThread[] = [
      {
        id: "idea-a",
        name: "Idea A · Claude",
        agent: "Claude",
        status: "idle",
        subtitle: "Starting…",
        streamBuffer: "",
        messages: [],
      },
    ];
    if (rivalIdeas) {
      fresh.push({
        id: "idea-b",
        name: "Idea B · Gemini",
        agent: "Gemini",
        status: "idle",
        subtitle: "Starting…",
        streamBuffer: "",
        messages: [],
      });
    }
    if (stressTest) {
      fresh.push({
        id: "stress-1",
        name: "Stress Test · Break It",
        agent: "Claude",
        status: "idle",
        subtitle: "Starting…",
        streamBuffer: "",
        messages: [],
      });
    }
    setThreads(fresh);
    setActiveThreadId("idea-a");
    setScreen("inventor");

    // Fire parallel local CLI runs right away!
    dispatchThread("idea-a", "Claude", prompt, title);
    if (rivalIdeas) {
      dispatchThread(
        "idea-b",
        "Gemini",
        `Propose a genuinely different rival engineering concept for this goal and compare tradeoffs concisely:\n${prompt}`,
        title
      );
    }
    if (stressTest) {
      dispatchThread(
        "stress-1",
        "Claude",
        `Act as an adversarial reviewer. List the 3 likeliest physical failure modes or hidden assumptions for this invention and how to test them:\n${prompt}`,
        title
      );
    }
  };

  const handleOpenExisting = (title: string) => {
    setProjectTitle(title);
    setThreads(makeSeedThreads(STARTERS[0].prompt));
    setActiveThreadId("idea-a");
    setScreen("inventor");
  };

  const handleSpawnStressTest = () => {
    const id = `stress-${Date.now()}`;
    const newThread: AgentThread = {
      id,
      name: "Stress Test · Break It",
      agent: "Claude",
      status: "idle",
      subtitle: "Starting…",
      streamBuffer: "",
      messages: [],
    };
    setThreads((prev) => [...prev, newThread]);
    setActiveThreadId(id);
    setScreen("inventor");
    dispatchThread(
      id,
      "Claude",
      `Try to break "${projectTitle}". Find the 3 worst real-world failure modes (weather, wear, cost, safety) and suggest concrete fixes.`,
      projectTitle
    );
  };

  const handleStopThread = (threadId: string) => {
    stopThreadRun(threadId).catch(() => {});
    setThreads((prev) =>
      prev.map((t) =>
        t.id === threadId ? { ...t, status: "idle", subtitle: "Stopped by user" } : t
      )
    );
  };

  const runningCount = threads.filter((t) => t.status === "running").length;
  const installedAgents = lab?.agents.filter((a) => a.installed).map((a) => a.name).join(" · ");

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="topbar-left">
          <button className="brand" onClick={() => setScreen("start")}>
            <Seal />
            <span>Invntr</span>
          </button>
          <span className="vdiv" />
          <span className="crumb">
            {screen === "start" ? (
              <strong>New Invention</strong>
            ) : screen === "lab" ? (
              <strong>Local Lab &amp; Journal</strong>
            ) : screen === "compare" ? (
              <>
                My Lab / {projectTitle} / <strong>Compare 3 Ideas</strong>
              </>
            ) : (
              <>
                My Lab / <strong>{projectTitle}</strong>
              </>
            )}
          </span>
        </div>

        <button className="status-pill" onClick={() => setScreen("lab")}>
          <span className={`dot ${runningCount > 0 ? "warn" : lab?.binary_found ? "ok" : "warn"}`} />
          <span>
            {runningCount > 0
              ? `${runningCount} parallel thread(s) streaming · ${lab?.instruments_count ?? 107} tools`
              : lab
                ? `${lab.instruments_count} lab tools · ${lab.sandbox}${installedAgents ? ` · ${installedAgents}` : ""}`
                : "107 lab tools · Local Sandbox"}
          </span>
        </button>

        <div className="topbar-right">
          <button className="btn" onClick={() => setShowExtMcp(true)}>
            External MCPs ({lab?.external_mcps_enabled ?? 0})
          </button>
          <button
            className={`btn ${screen === "lab" ? "primary" : ""}`}
            onClick={() => setScreen(screen === "lab" ? "inventor" : "lab")}
          >
            {screen === "lab" ? "Back to Project" : `Local Lab (${lab?.journal_runs ?? 0})`}
          </button>
          {screen !== "start" && screen !== "lab" && (
            <>
              <button
                className="btn"
                onClick={() => setScreen(screen === "compare" ? "inventor" : "compare")}
              >
                {screen === "compare" ? "Live Model" : "Compare Ideas"}
              </button>
              <button className="btn warn" onClick={handleSpawnStressTest}>
                Try to Break It
              </button>
            </>
          )}
          <button
            className="btn"
            onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
          >
            {theme === "dark" ? "Light" : "Dark"}
          </button>
        </div>
      </header>

      {screen === "start" && (
        <StartScreen onLaunch={handleLaunch} onOpenExisting={handleOpenExisting} />
      )}

      {screen === "inventor" && (
        <InventorView
          projectTitle={projectTitle}
          threads={threads}
          activeThreadId={activeThreadId}
          onSelectThread={setActiveThreadId}
          onSendInThread={(tid, prompt, ag) => dispatchThread(tid, ag, prompt, projectTitle)}
          onStopThread={handleStopThread}
          onSpawnStressTest={handleSpawnStressTest}
          onNewInvention={() => setScreen("start")}
          onOpenCompare={() => setScreen("compare")}
          onInspectReceipt={setReceipt}
          onSliderRunDone={refreshLab}
        />
      )}

      {screen === "compare" && (
        <CompareView
          onNewInvention={() => setScreen("start")}
          onOpenWinner={() => setScreen("inventor")}
        />
      )}

      {screen === "lab" && <LocalLabView lab={lab} onRefreshLab={refreshLab} />}

      {receipt && <ReceiptModal receipt={receipt} onClose={() => setReceipt(null)} />}
      {showExtMcp && (
        <ExternalMcpModal onClose={() => setShowExtMcp(false)} onSaved={refreshLab} />
      )}
    </div>
  );
}
