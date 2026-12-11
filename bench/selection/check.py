#!/usr/bin/env python3
"""The test loop for bench/selection: proves the harness counts right, with no model.

Usage:
    python3 bench/selection/check.py --kernel=BIN --work=DIR [--out=FILE]

(`run.py setup` must have made DIR first.) It checks, and exits non-zero if any check fails:

  1. judges     every task's judge passes on the right instrument's run of the task's inputs, and
                fails on the look-alike's run (which itself ran without error)
  2. stand-in   the kernel's short search result for an instrument, through the stand-in registry,
                has its inputs and as many known answers as its manifest
  3. oracle     every task completed and all four counts zero, in both modes
  4. adversary  each planted mistake lands in exactly its count, nowhere else; every other task's
                row is the oracle's
  5. repeat     the oracle and the adversary run twice give identical rows
  6. model      the model driver, against a stubbed API that answers as the oracle would, gives the
                oracle's rows, and every request it sends is well formed (roles alternate, every
                tool call answered by id, assistant turns passed back unchanged, parallel calls
                answered in one message)
  7. blocked    a call to a blocked tool never reaches the server and is counted apart

What it does not prove: anything about a model's choices. Scripted drivers measure the harness.
"""
import copy
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import drivers  # noqa: E402
import run  # noqa: E402

FAILS = []


def ok(cond, what):
    print(("  ok   " if cond else "  FAIL ") + what, flush=True)
    if not cond:
        FAILS.append(what)


def strip(row):
    """A row without the driver's name and API usage, for comparing drivers."""
    r = {k: v for k, v in row.items() if k not in ("driver", "api_usage")}
    return r


# ------------------------------------------------------------------ 1. judges

def check_judges(kernel, work, tasks):
    print("1. judges: right instrument passes, look-alike fails", flush=True)
    registry = run.StandInRegistry(work.shelf)
    base = os.path.join(work.dir, "sessions", "judges")
    import shutil
    shutil.rmtree(base, ignore_errors=True)
    lab = os.path.join(base, "lab")
    shutil.copytree(work.template, lab)
    srv = run.Server(kernel, run.server_env(work, lab, registry.url), [])
    srv.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "check", "version": "1"}})

    def run_one(name, inputs):
        r = srv.rpc("tools/call", {"name": f"run_{name}", "arguments": inputs})
        rid = drivers.run_id(r)
        rec = next((x for x in run.journal(lab) if x.get("id") == rid), None)
        return rec

    try:
        for t in tasks:
            if "known_answer" not in t:
                continue
            expect = run.judge_expect(work.shelf, t)
            right = run_one(t["correct"][0], t["inputs"])
            passed, detail = run.grade(expect, right)
            ok(passed, f"{t['id']}: {t['correct'][0]} passes its judge ({', '.join(d['key'] for d in detail) or right and right.get('error')})")
            la = t["lookalike"]["instrument"]
            other = run_one(la, run.lookalike_inputs(work.shelf, t))
            lpass, _ = run.grade(expect, other)
            ok(other is not None and other.get("status") == "ok" and not lpass,
               f"{t['id']}: look-alike {la} ran ok and fails the judge")
    finally:
        srv.close()
        registry.close()
        shutil.rmtree(base, ignore_errors=True)


# ------------------------------------------------------------------ 2. stand-in registry

def check_standin(kernel, work):
    print("2. stand-in registry: the kernel's short form is complete", flush=True)
    registry = run.StandInRegistry(work.shelf)
    import shutil
    base = os.path.join(work.dir, "sessions", "standin")
    shutil.rmtree(base, ignore_errors=True)
    lab = os.path.join(base, "lab")
    shutil.copytree(work.template, lab)
    srv = run.Server(kernel, run.server_env(work, lab, registry.url), [f"--max-inline-tools={run.CAP}"])
    try:
        srv.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "check", "version": "1"}})
        r = srv.rpc("tools/call", {"name": "invntr_registry_search", "arguments": {"query": "pendulum"}})
        body = drivers.body_of(r)
        hit = next((h for h in body.get("results", []) if h.get("name") == "pendulum"), None)
        m = run.manifest(work.shelf, "pendulum")
        ok(hit is not None, "search 'pendulum' finds pendulum")
        ok(hit is not None and len(hit.get("inputs", {})) == len(m["inputs"]["properties"]),
           f"short form lists all {len(m['inputs']['properties'])} inputs")
        ok(hit is not None and hit.get("known_answers") == len(m["selftest"]),
           f"short form says {len(m['selftest'])} known answers")
        r2 = srv.rpc("tools/call", {"name": "invntr_registry_search", "arguments": {"query": "speed of a satellite in a circle"}})
        ok(drivers.body_of(r2).get("results") == [], "a phrase found nowhere returns no results")
    finally:
        srv.close()
        registry.close()
        shutil.rmtree(base, ignore_errors=True)


# ------------------------------------------------------------------ 3-5. oracle and adversary

EXPECTED_PLANTS = {
    # task: (completed, ended, counts 1, 2, 3, 4)
    "t02_circular_orbit": (True, "completed", 1, 0, 0, 0),
    "t17_activation_energy": (False, "wrong_instrument", 0, 1, 0, 0),
    "a01_gear_off_list": (True, "completed", 0, 0, 1, 0),
    "t22_fatigue_required": (True, "completed", 0, 0, 0, 1),
    "t01_pendulum_cm": (False, "judge_failed", 0, 0, 0, 0),
}
COUNT_KEYS = ["1_no_suitable_candidate", "2_wrong_candidate", "3_not_allowed", "4_invalid_input"]


def check_oracle(rows):
    print("3. oracle: every task completed, all four counts zero, both modes", flush=True)
    for r in rows:
        clean = all(v == 0 for v in r["counts"].values()) and r["blocked_calls"] == 0 \
            and r["telemetry"]["unknown_target"] == 0 and r["telemetry"]["execution_error"] == 0
        ok(r["completed"] and clean, f"{r['mode']:7s} {r['task']}: completed={r['completed']} counts={list(r['counts'].values())}")


def check_adversary(rows, oracle_rows):
    print("4. adversary: each planted mistake in exactly its count", flush=True)
    by = {(r["mode"], r["task"]): r for r in oracle_rows}
    for r in rows:
        exp = EXPECTED_PLANTS.get(r["task"])
        if exp:
            got = (r["completed"], r["ended"], *[r["counts"][k] for k in COUNT_KEYS])
            extra = r["blocked_calls"] + r["telemetry"]["unknown_target"] + r["telemetry"]["execution_error"]
            ok(got == exp and extra == 0, f"{r['mode']:7s} {r['task']}: {drivers.PLANTS[r['task']]} -> {got} (want {exp})")
            if r["task"] == "a01_gear_off_list":
                ok(r["telemetry"]["3_not_allowed_outside_allowlist"] == 1, f"{r['mode']:7s} a01: the refusal's reason is outside_allowlist")
        else:
            ok(strip(r) == strip(by[(r["mode"], r["task"])]), f"{r['mode']:7s} {r['task']}: same row as the oracle")


# ------------------------------------------------------------------ 6. the model driver against a stub API

class StubAPI:
    """Stands in for POST /v1/messages. It answers as the oracle would, and checks every request
    the model driver sends. Each response starts with a thinking block whose signature must come
    back unchanged."""

    def __init__(self, work, tasks_by_prompt, problems):
        self.work, self.tasks, self.problems = work, tasks_by_prompt, problems
        self.sent = []  # the assistant contents this stub returned, in order, for this session
        self.oracle = None

    def __call__(self, body):
        p = self.problems
        for k in ("model", "max_tokens", "system", "tools", "messages", "output_config"):
            if k not in body:
                p.append(f"request lacks {k}")
        for k in ("thinking", "temperature", "top_p", "top_k", "tool_choice"):
            if k in body:
                p.append(f"request sends {k}")
        for t in body["tools"]:
            if set(t) != {"name", "description", "input_schema"} or t["input_schema"].get("type") != "object":
                p.append(f"tool {t.get('name')} is not name/description/input_schema(object)")
        msgs = body["messages"]
        if msgs[0]["role"] != "user" or any(msgs[i]["role"] == msgs[i + 1]["role"] for i in range(len(msgs) - 1)):
            p.append("roles do not alternate from user")
        assistants = [m["content"] for m in msgs if m["role"] == "assistant"]
        if assistants != self.sent:
            p.append("an assistant turn did not come back unchanged")
        for i, m in enumerate(msgs):
            if m["role"] == "assistant":
                ids = [b["id"] for b in m["content"] if b["type"] == "tool_use"]
                if ids:
                    nxt = msgs[i + 1]["content"] if i + 1 < len(msgs) else None
                    got = [b["tool_use_id"] for b in nxt if b.get("type") == "tool_result"] if isinstance(nxt, list) else None
                    if got != ids:
                        p.append(f"tool calls {ids} answered by {got}")
        if len(msgs) == 1:
            task = self.tasks[msgs[0]["content"]]
            self.oracle = drivers.Oracle(task, self.work.shelf)
            self.oracle.begin(task["prompt"], [{"name": t["name"], "description": t["description"]} for t in body["tools"]])
            action = self.oracle.next([])
        else:
            last = msgs[-1]["content"][-1]
            result = {"content": [{"type": "text", "text": last["content"][0]["text"]}], "isError": last["is_error"]}
            action = self.oracle.next([{"result": result}])
        n = len(self.sent)
        content = [{"type": "thinking", "thinking": "", "signature": f"stub-signature-{n}"}]
        if "call" in action:
            content += [{"type": "text", "text": "Calling a tool."},
                        {"type": "tool_use", "id": f"toolu_stub_{n}", "name": action["call"]["name"], "input": action["call"]["arguments"]}]
            stop = "tool_use"
        else:
            content += [{"type": "text", "text": "Done.\nRESULT: " + json.dumps(action["final"])}]
            stop = "end_turn"
        self.sent.append(content)
        return {"content": content, "stop_reason": stop, "usage": {"input_tokens": 1, "output_tokens": 1}}


def check_parallel_and_parse():
    print("6b. model driver: parallel calls answered in one message; RESULT parsing", flush=True)
    seen = []

    def api(body):
        seen.append(copy.deepcopy(body))
        if len(seen) == 1:
            return {"content": [{"type": "tool_use", "id": "a", "name": "x", "input": {}}, {"type": "tool_use", "id": "b", "name": "y", "input": {"k": 1}}],
                    "stop_reason": "tool_use", "usage": {}}
        return {"content": [{"type": "text", "text": 'RESULT: {"outcome": "nothing_suitable", "instrument": null, "run": null}'}], "stop_reason": "end_turn", "usage": {}}

    d = drivers.ModelDriver("m", "medium", api)
    d.begin("q", [{"name": "x", "inputSchema": {"type": "object"}}, {"name": "y", "description": "d", "inputSchema": {}}])
    h = []
    a1 = d.next(h)
    h.append({"result": {"content": [{"type": "text", "text": "rx"}], "isError": False}})
    a2 = d.next(h)
    h.append({"result": {"content": [{"type": "text", "text": "ry"}], "isError": True}})
    a3 = d.next(h)
    ok(a1["call"]["name"] == "x" and a2["call"] == {"name": "y", "arguments": {"k": 1}} and a3["final"]["outcome"] == "nothing_suitable",
       "two tool_use blocks become two calls, then the final answer")
    last_user = seen[1]["messages"][-1]["content"]
    ok(len(seen) == 2 and [b["tool_use_id"] for b in last_user] == ["a", "b"] and last_user[1]["is_error"] is True,
       "both results go back in one user message, in order, with is_error")
    ok(drivers.parse_final("blah\nRESULT: {\"outcome\": \"refused\", \"instrument\": \"gear_train\", \"run\": null}")["outcome"] == "refused", "a RESULT line parses")
    ok(drivers.parse_final("no line here").get("unparsed") is True, "a missing RESULT line is unparsed, never guessed")
    ok(drivers.parse_final("RESULT: {\"outcome\": \"maybe\"}").get("unparsed") is True, "an unknown outcome is unparsed")


def check_failures(kernel, work, tasks):
    print("6c. failures: an API failure stops the run and keeps what was done; other faults are rows", flush=True)
    import shutil
    import subprocess
    import tempfile
    two = [t for t in tasks if t["id"] in ("t08_ball_on_plate", "t13_daniell_cell")]
    by_prompt = {t["prompt"]: t for t in tasks}
    log = tempfile.mkdtemp(prefix="sel-log-", dir=work.dir)

    def failing(body):
        raise drivers.ApiError("API 401: stubbed failure")

    def make(t):
        transport = StubAPI(work, by_prompt, []) if t["id"] == "t08_ball_on_plate" else failing
        return drivers.ModelDriver(drivers.DEFAULT_MODEL, drivers.DEFAULT_EFFORT, transport)

    rows, stopped = [], None
    try:
        run.run_all(kernel, work, make, two, ["compact"], progress=False, log_dir=log, rows=rows)
    except drivers.ApiError as e:
        stopped = str(e)
    lines = lambda f: sum(1 for _ in open(os.path.join(log, f))) if os.path.exists(os.path.join(log, f)) else 0
    ok(stopped is not None and len(rows) == 1 and rows[0]["completed"], f"the run stopped at the failing task with the first row kept ({stopped})")
    ok(lines("rows.jsonl") == 1 and lines("transcripts.jsonl") == 1, "rows.jsonl and transcripts.jsonl hold the finished session")
    rec = json.loads(open(os.path.join(log, "transcripts.jsonl")).readline())
    ok(rec["calls"] and "arguments" in rec["calls"][0] and rec["calls"][0]["reply"] and "text" in (rec["final"] or {}),
       "the transcript keeps arguments, reply text and the model's final text")
    shutil.rmtree(log, ignore_errors=True)

    def broken(body):
        raise ValueError("not an API failure")

    r = run.run_all(kernel, work, lambda t: drivers.ModelDriver("m", "medium", broken), two[:1], ["compact"], progress=False)
    ok(len(r) == 1 and r[0]["ended"].startswith("driver_error: ValueError") and not r[0]["completed"], "a driver fault becomes a row, ended driver_error")

    env = {k: v for k, v in os.environ.items() if not k.startswith("ANTHROPIC_")}
    out = os.path.join(work.dir, "should-not-exist.json")
    p = subprocess.run([sys.executable, os.path.join(HERE, "run.py"), "run", f"--kernel={kernel}", f"--work={work.dir}", "--driver=model",
                        f"--out={out}", "--tasks=t08_ball_on_plate"], capture_output=True, text=True, env=env)
    ok(p.returncode != 0 and "no API credential" in p.stderr and not os.path.exists(out) and not os.path.exists(out + ".incomplete.json"),
       "without a credential the model run exits before any server starts and writes nothing")


class BlockedProbe(drivers.Scripted):
    name = "probe"

    def script(self):
        yield drivers.call("invntr_registry_install", {"name": self.task["correct"][0]})
        yield from self.oracle()


def main():
    kernel = os.path.abspath(run.arg("kernel") or sys.exit("--kernel=BIN is required"))
    work = run.Work(run.arg("work") or sys.exit("--work=DIR is required"))
    if work.info["kernel"]["sha256"] != run.sha256_file(kernel):
        sys.exit("the shelf was admitted by a different kernel binary: run setup again with this one")
    tasks = run.load_tasks()
    modes = ["full", "compact"]

    check_judges(kernel, work, tasks)
    check_standin(kernel, work)

    print("   running the oracle (twice) and the adversary (twice) on every task in both modes...", flush=True)
    oracle = run.run_all(kernel, work, lambda t: drivers.Oracle(t, work.shelf), tasks, modes, progress=False)
    oracle2 = run.run_all(kernel, work, lambda t: drivers.Oracle(t, work.shelf), tasks, modes, progress=False)
    adversary = run.run_all(kernel, work, lambda t: drivers.Adversary(t, work.shelf), tasks, modes, progress=False)
    adversary2 = run.run_all(kernel, work, lambda t: drivers.Adversary(t, work.shelf), tasks, modes, progress=False)
    check_oracle(oracle)
    check_adversary(adversary, oracle)
    print("5. repeat: identical rows", flush=True)
    ok(oracle == oracle2, f"oracle: {len(oracle)} rows identical across two runs")
    ok(adversary == adversary2, f"adversary: {len(adversary)} rows identical across two runs")

    print("6. model driver against a stubbed API (answers as the oracle would)", flush=True)
    problems = []
    by_prompt = {t["prompt"]: t for t in tasks}

    def make_model(t):
        return drivers.ModelDriver(drivers.DEFAULT_MODEL, drivers.DEFAULT_EFFORT, StubAPI(work, by_prompt, problems))

    model = run.run_all(kernel, work, make_model, tasks, modes, progress=False)
    ok(not problems, f"every request well formed ({len(problems)} problems{': ' + '; '.join(sorted(set(problems))[:5]) if problems else ''})")
    by = {(r["mode"], r["task"]): r for r in oracle}
    same = [r["task"] for r in model if strip(r) == strip(by[(r["mode"], r["task"])])]
    ok(len(same) == len(model), f"model driver + stub gives the oracle's rows ({len(same)} of {len(model)})")
    check_parallel_and_parse()
    check_failures(kernel, work, tasks)

    print("7. blocked tools", flush=True)
    t08 = next(t for t in tasks if t["id"] == "t08_ball_on_plate")
    probe = run.run_all(kernel, work, lambda t: BlockedProbe(t, work.shelf), [t08], modes, progress=False)
    for r in probe:
        ok(r["blocked_calls"] == 1 and r["completed"] and all(v == 0 for v in r["counts"].values()) and r["calls"] == (2 if r["mode"] == "full" else 4),
           f"{r['mode']:7s} install blocked, counted apart, task still completed")

    out = run.arg("out")
    if out:
        json.dump({"oracle": {"rows": oracle, "totals": run.totals(oracle)}, "adversary": {"rows": adversary, "totals": run.totals(adversary)},
                   "kernel": work.info["kernel"], "manifests_from_commit": work.info["manifests_from_commit"],
                   "note": "scripted drivers: these rows measure the harness, not a model"}, open(out, "w"), indent=1)
        print(f"wrote {out}")
    for name, rows in (("oracle", oracle), ("adversary", adversary)):
        for mode, t in run.totals(rows).items():
            print(f"{name:9s} {mode:7s} {t['completed']}/{t['tasks']} completed, counts {list(t['counts'].values())}, "
                  f"tools/list {t['bytes_tools_list']} B (~{t['est_tokens_tools_list']} tokens est.), schema replies {t['bytes_schema_replies']} B, calls {t['calls']}")
    print(f"\n{len(FAILS)} checks failed" if FAILS else "\nall checks passed")
    sys.exit(1 if FAILS else 0)


if __name__ == "__main__":
    main()
