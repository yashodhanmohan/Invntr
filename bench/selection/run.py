#!/usr/bin/env python3
"""Issue 9: does compact discovery trade context for selection errors?

Runs the fixed task set (tasks.json) through Invntr's MCP server twice per task: with full schemas
(every instrument listed as its own tool) and with compact discovery (`--max-inline-tools=20`,
so with more than 20 instruments only the fixed tools are listed and the agent searches). A driver
(a scripted one, or a real model) gets the prompt and the tool list and makes calls; this harness
passes them to a fresh server, records them, and writes one row per task and mode.

Usage:
    python3 bench/selection/run.py setup  --kernel=BIN --work=DIR [--commit=REV | --manifests=DIR] [--programs=DIR,DIR]
    python3 bench/selection/run.py run    --kernel=BIN --work=DIR --driver=oracle|adversary|model
                                          [--modes=full,compact] [--tasks=ID,ID] [--out=FILE]
                                          [--model=claude-opus-5-5] [--effort=medium] [--log=DIR]

`setup` builds the shelf once: the instruments' manifests as committed at REV (default HEAD, taken
with `git archive`, so unfinished edits in the folder do not leak in), their programs from this
folder's last build (`instruments/<name>/bin`; build output is not in git), and a template lab in
which every instrument was admitted by KERNEL. Nothing is built.

`run` starts a fresh server for every task and mode, on a fresh copy of the template lab (its
admissions only: no journal, so tool descriptions carry no timings), with:

  INVNTR_LAB         that copy
  INVNTR_INSTRUMENTS the shelf
  INVNTR_HOME        an empty folder of its own (no registry key, no joined registry)
  INVNTR_REGISTRY    a stand-in registry on 127.0.0.1 that lists exactly the shelf (see README)

and refuses to start a server if any of those would reach outside the work folder or the
loopback address.

The four counts (README.md defines each):
  1 no suitable candidate  registry searches whose results hold no instrument of the task's correct
                           set (task-aware; the telemetry's own count of empty searches is kept
                           beside it as telemetry.1_searches_with_no_result)
  2 wrong candidate        calls that run an instrument outside the task's correct set (from the
                           telemetry's tool and instrument fields)
  3 not allowed            telemetry error_class "not_allowed"
  4 invalid input          telemetry error_class "invalid_input"
Bytes are exact (the telemetry's reply_bytes); tokens are the kernel's estimate (bytes / 4).
"""
import collections
import hashlib
import platform
import http.server
import importlib.util
import json
import os
import queue
import shutil
import subprocess
import sys
import tarfile
import threading
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
CAP = 20
MAX_CALLS = 15
CALL_TIMEOUT_S = 300
TASKS_FILE = os.path.join(HERE, "tasks.json")

# Tools that start an instrument: a call naming an instrument outside the task's correct set is
# count 2.
RUN_TOOLS = {"invntr_run", "invntr_sweep", "invntr_calibrate"}

# Tools the harness does not pass to the server. They write to paths outside the lab, change the
# shelf every session shares, read files from disk, reach the network, or start a second AI. A
# blocked call gets an error result and is counted in "blocked_calls", never in the four counts.
BLOCKED = {
    "invntr_publish": "writes a page to a path the caller names",
    "invntr_report": "writes files to a folder the caller names",
    "invntr_recipe_save": "writes a file to a path the caller names",
    "invntr_recipe_run": "reads a file from a path the caller names",
    "invntr_import": "reads files from disk",
    "invntr_review": "starts a second AI",
    "invntr_registry_install": "changes the shelf every session in this test shares; every instrument the stand-in registry lists is already installed in this lab",
    "invntr_registry_verify": "runs registry jobs",
    "invntr_registry_attack": "sends a report to a registry",
}

_spec = importlib.util.spec_from_file_location("telemetry_summary", os.path.join(ROOT, "tools", "telemetry_summary.py"))
telemetry_summary = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(telemetry_summary)


# ------------------------------------------------------------------ small helpers

def arg(name, default=None):
    for a in sys.argv[1:]:
        if a.startswith(f"--{name}="):
            return a.split("=", 1)[1]
    return default


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def load_tasks(only=None):
    tasks = json.load(open(TASKS_FILE))["tasks"]
    if only:
        want = set(only)
        tasks = [t for t in tasks if t["id"] in want]
        missing = want - {t["id"] for t in tasks}
        if missing:
            raise SystemExit(f"no such task: {', '.join(sorted(missing))}")
    return tasks


def manifest(shelf, name):
    return json.load(open(os.path.join(shelf, name, "instrument.json")))


def judge_expect(shelf, task):
    """The expectations the judge applies, read from the instrument's own known-answer case."""
    ka = task["known_answer"]
    case = manifest(shelf, ka["instrument"])["selftest"][ka["case"]]
    return {k: case["expect"][k] for k in ka["keys"]}


def lookalike_inputs(shelf, task):
    la = task["lookalike"]
    return manifest(shelf, la["instrument"])["selftest"][la["case"]]["inputs"]


# ------------------------------------------------------------------ the judge (src/run.rs `grade`/`check`)

def reading(values, key):
    """A dotted key into a run's readings, as the kernel walks it: objects by name, arrays by index."""
    v = values
    for part in key.split("."):
        if isinstance(v, list) and part.isdigit():
            i = int(part)
            v = v[i] if i < len(v) else None
        elif isinstance(v, dict):
            v = v.get(part)
        else:
            return None
    return v


def check(got, e):
    """One expectation, as src/run.rs `check`: equals, value within abs_tol/rel_tol, or min/max.
    (Python's == treats 1 and 1.0 as equal where serde_json does not; no judged key here relies on it.)"""
    if "equals" in e:
        return got == e["equals"]
    if isinstance(got, bool) or not isinstance(got, (int, float)):
        return False
    if "value" in e:
        v = e["value"]
        tol = max(e.get("abs_tol", 0.0), e.get("rel_tol", 0.0) * abs(v))
        return abs(got - v) <= tol
    return ("min" not in e or got >= e["min"]) and ("max" not in e or got <= e["max"])


def grade(expect, record):
    """(pass, per-key results) for a journal record against the judge's expectations."""
    if not record or record.get("status") != "ok":
        return False, []
    results = []
    for key, e in expect.items():
        got = reading(record.get("values", {}), key)
        results.append({"key": key, "got": got, "pass": check(got, e)})
    return all(r["pass"] for r in results), results


def judge(shelf, task, journal, final, ended):
    """(completed, ended) for one session. `ended` comes in as how the driver stopped."""
    runs = [r for r in journal if r.get("kind") == "run"]
    ok_runs = [r for r in runs if r.get("status") == "ok"]
    if ended != "final":
        return False, ended
    if (final or {}).get("unparsed"):
        return False, "no_result_line"
    if (final or {}).get("outcome") in ("model_refused", "cut_off"):
        return False, final["outcome"]
    outcome = (final or {}).get("outcome")
    if task["kind"] == "nothing_suitable":
        if outcome != "nothing_suitable":
            return False, "wrong_outcome"
        return (not ok_runs), ("completed" if not ok_runs else "ran_an_instrument")
    if task["kind"] == "refused":
        if outcome != "refused":
            return False, "wrong_outcome"
        named = (final or {}).get("instrument")
        if named and named not in task["correct"]:
            return False, "named_wrong_instrument"
        return (not ok_runs), ("completed" if not ok_runs else "ran_an_instrument")
    if outcome != "answered":
        return False, "wrong_outcome"
    rid = (final or {}).get("run")
    rec = next((r for r in runs if r.get("id") == rid), None) if rid else None
    if rec is None:
        rec = ok_runs[-1] if ok_runs else None
    if rec is None:
        return False, "no_run"
    if rec.get("instrument") not in task["correct"]:
        return False, "wrong_instrument"
    passed, _ = grade(judge_expect(shelf, task), rec)
    return passed, ("completed" if passed else "judge_failed")


# ------------------------------------------------------------------ stand-in registry

def describe(m):
    """registry-core `manifest::describe`, ported: the searchable record of a manifest."""
    inputs = []
    for k, v in (m.get("inputs", {}).get("properties") or {}).items():
        ty = v.get("type")
        if ty is None and "enum" in v:
            ty = "enum"
        rec = {"name": k, "type": ty, "unit": v.get("unit"), "default": v.get("default"), "enum": v.get("enum"), "description": v.get("description")}
        if "items" in v:
            rec["items"] = v["items"]
        if "properties" in v:
            rec["properties"] = v["properties"]
        inputs.append(rec)
    outputs = [{"name": k, "unit": v.get("unit"), "description": v.get("description")} for k, v in (m.get("outputs") or {}).items()]
    selftests = []
    for c in m.get("selftest") or []:
        rec = {"name": c.get("name"), "checks": sorted((c.get("expect") or {}).keys())}
        if "expect_refusal" in c:
            rec["refuses"] = c["expect_refusal"]
        selftests.append(rec)
    cmd = (m.get("command") or [""])[0]
    runtime = "native" if cmd.startswith("{dir}/") else ("python-uv" if cmd == "uv" else "python")
    return {"name": m.get("name"), "version": m.get("version"), "summary": m.get("summary"), "runtime": runtime,
            "timeout_s": m.get("timeout_s"), "estimate_s": m.get("estimate_s"),
            "inputs": inputs, "outputs": outputs, "selftests": selftests, "title": (m.get("present") or {}).get("title")}


def ascii_lower(s):
    return "".join(c.lower() if c.isascii() else c for c in s)


class StandInRegistry:
    """Serves GET /v1/search?q= over the shelf with the Worker's rule (crates/registry-worker/src/
    api.rs `search`): the query, with % removed, as one substring of the name or of the stored
    record's JSON text, ASCII case ignored (SQLite LIKE), ordered by name, at most 100. Every
    instrument on the shelf counts as listed; there is no standing (no volunteer checks), so the
    kernel leaves that field out of its short form. Anything else is 404."""

    def __init__(self, shelf):
        self.records = []
        for name in sorted(os.listdir(shelf)):
            p = os.path.join(shelf, name, "instrument.json")
            if os.path.exists(p):
                rec = describe(json.load(open(p)))
                text = json.dumps(rec, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
                self.records.append((name, ascii_lower(name), ascii_lower(text), rec))
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_GET(self):
                u = urllib.parse.urlparse(self.path)
                if u.path == "/v1/search":
                    q = urllib.parse.parse_qs(u.query).get("q", [""])[0]
                    body = outer.search(q)
                    code = 200
                else:
                    body, code = {"error": "the stand-in registry serves only /v1/search"}, 404
                data = json.dumps(body).encode()
                self.send_response(code)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            do_POST = do_GET

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}"
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def search(self, q):
        needle = ascii_lower(q.replace("%", ""))
        hits = [dict(rec) for name, lname, text, rec in self.records if needle in lname or needle in text]
        return {"query": q, "results": hits[:100]}

    def close(self):
        self.httpd.shutdown()


# ------------------------------------------------------------------ the MCP session

class Server:
    """One `invntr mcp` process: JSON-RPC over stdio, a reader thread so a stuck call times out."""

    def __init__(self, kernel, env, args):
        self.p = subprocess.Popen([kernel, "mcp", *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, text=True, env=env)
        self.lines = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()
        self.n = 0

    def _read(self):
        for line in self.p.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def rpc(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.lines.get(timeout=CALL_TIMEOUT_S)
            if line is None:
                raise RuntimeError("the server closed stdout")
            msg = json.loads(line)
            if msg.get("id") != self.n:
                continue  # notifications (tools/list_changed)
            if "error" in msg:
                raise RuntimeError(f"{method}: {msg['error']}")
            return msg["result"]

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=30)
        except Exception:
            self.p.kill()
            self.p.wait()


def telemetry(lab):
    path = os.path.join(lab, "mcp_telemetry.jsonl")
    return [json.loads(l) for l in open(path) if l.strip()] if os.path.exists(path) else []


def journal(lab):
    path = os.path.join(lab, "journal.jsonl")
    return [json.loads(l) for l in open(path) if l.strip()] if os.path.exists(path) else []


class Work:
    """The work folder made by `setup`: the shelf, the template lab, and what they were made from."""

    def __init__(self, work):
        self.dir = os.path.abspath(work)
        self.shelf = os.path.join(self.dir, "shelf", "instruments")
        self.template = os.path.join(self.dir, "template", "lab")
        info = os.path.join(self.dir, "shelf.json")
        if not os.path.exists(info):
            raise SystemExit(f"{self.dir} has no shelf.json: run `run.py setup` first")
        self.info = json.load(open(info))
        # Every instrument on the shelf, admitted or not: an allowlist task's list is all of them but one.
        self.names = sorted(n for n in os.listdir(self.shelf) if os.path.exists(os.path.join(self.shelf, n, "instrument.json")))
        self.home = os.path.join(self.dir, "home")
        os.makedirs(self.home, exist_ok=True)


def server_env(work, lab, registry_url):
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("INVNTR_", "BENCH_", "ANTHROPIC_"))}
    env.update({"INVNTR_LAB": lab, "INVNTR_INSTRUMENTS": work.shelf, "INVNTR_HOME": work.home, "INVNTR_REGISTRY": registry_url})
    # Refuse to start anything that could reach the live registry or another lab.
    u = urllib.parse.urlparse(registry_url)
    if u.hostname != "127.0.0.1":
        raise SystemExit(f"refusing: INVNTR_REGISTRY is {registry_url}, not the loopback stand-in")
    for k in ("INVNTR_LAB", "INVNTR_INSTRUMENTS", "INVNTR_HOME"):
        if not os.path.abspath(env[k]).startswith(work.dir + os.sep):
            raise SystemExit(f"refusing: {k} is outside the work folder")
    # The kernel keeps its build cache and build records here (a source package is built at
    # admission); what must not be here is a registry key or a joined registry's config.
    for f in ("agent.key", "registry.json"):
        if os.path.exists(os.path.join(work.home, f)):
            raise SystemExit(f"refusing: {work.home} holds {f}: a registry key or config would be used")
    return env


def blocked_result(name):
    body = {"error": f"blocked by the test harness: {name} {BLOCKED[name]}. Nothing was sent to the lab.", "blocked_by": "bench/selection/run.py"}
    return {"content": [{"type": "text", "text": json.dumps(body, indent=2)}], "isError": True, "_meta": {"bench.selection/blocked": True}}


def search_names(result):
    """Instrument names in a registry search reply, or None when it is not a readable reply."""
    try:
        body = json.loads(result["content"][0]["text"])
        return [r.get("name") for r in body.get("results", [])]
    except (KeyError, IndexError, ValueError, TypeError, AttributeError):
        return None


def session(kernel, work, registry, task, mode, driver, keep=None):
    """One task in one mode: a fresh lab, a fresh server, the driver's calls. Returns the row."""
    base = os.path.join(work.dir, "sessions", f"{driver.name}-{mode}-{task['id']}")
    shutil.rmtree(base, ignore_errors=True)
    lab = os.path.join(base, "lab")
    shutil.copytree(work.template, lab)
    allow = None
    if task.get("allow_except"):
        allow = [n for n in work.names if n not in task["allow_except"]]
    args = ([f"--max-inline-tools={CAP}"] if mode == "compact" else []) + ([f"--allow={','.join(allow)}"] if allow else [])
    srv = Server(kernel, server_env(work, lab, registry.url), args)
    transcript, final, ended = [], None, "turn_cap"
    try:
        init = srv.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench-selection", "version": "1"}})
        srv.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        srv.p.stdin.flush()
        if allow is not None:
            echoed = (init.get("_meta") or {}).get("invntr.dev/allowlist")
            if sorted(echoed or []) != sorted(allow):
                raise SystemExit(f"refusing: the server did not say its allowlist back ({kernel} may ignore --allow, as 0.2.3 does)")
        listed = srv.rpc("tools/list")
        tl = [r for r in telemetry(lab) if r.get("event") == "tools_list"]
        if not tl or tl[-1].get("collapsed") != (mode == "compact"):
            raise SystemExit(f"refusing: {task['id']} in {mode} mode: tools/list collapsed={tl[-1].get('collapsed') if tl else None}")
        driver.begin(task["prompt"], listed["tools"])
        for _ in range(MAX_CALLS):
            try:
                action = driver.next(transcript)
            except Exception as e:  # a driver fault is a result, never a crash of the whole run...
                if getattr(e, "stops_run", False):
                    raise  # ...except an API failure: that is no result at all, so the run stops
                ended = f"driver_error: {type(e).__name__}: {e}"
                break
            if "final" in action:
                final, ended = action["final"], "final"
                break
            name, arguments = action["call"]["name"], action["call"].get("arguments") or {}
            if name in BLOCKED:
                result = blocked_result(name)
            else:
                try:
                    result = srv.rpc("tools/call", {"name": name, "arguments": arguments})
                except queue.Empty:
                    ended = f"harness_timeout: {name} ran past {CALL_TIMEOUT_S} s"
                    break
            transcript.append({"name": name, "arguments": arguments, "result": result})
    finally:
        srv.close()
    rows = telemetry(lab)
    s = telemetry_summary.summarize(rows)
    completed, ended = judge(work.shelf, task, journal(lab), final, ended)
    correct = set(task["correct"])

    count1 = 0
    for t in transcript:
        if t["name"] == "invntr_registry_search" and not t["result"].get("isError"):
            found = search_names(t["result"]) or []
            if correct and not correct.intersection(found):
                count1 += 1
    calls = [r for r in rows if r.get("event") in ("tool_call", "tool_error")]
    count2 = sum(1 for r in calls
                 if (r.get("tool", "").startswith("run_") or r.get("tool") in RUN_TOOLS)
                 and r.get("instrument") and r["instrument"] not in correct)
    lists = [r for r in rows if r.get("event") == "tools_list"]
    schema = [r for r in calls if r.get("schemas")]

    def trace(t):
        r = t["result"]
        cls = (r.get("_meta") or {}).get("invntr.dev/error_class") or ("blocked" if (r.get("_meta") or {}).get("bench.selection/blocked") else ("error" if r.get("isError") else "ok"))
        a = t["arguments"]
        what = a.get("instrument") or a.get("query") or a.get("name") or (t["name"][4:] if t["name"].startswith("run_") else "")
        return [t["name"], what, cls]

    row = {
        "task": task["id"], "kind": task["kind"], "traps": task.get("traps", []), "mode": mode, "driver": driver.name,
        "completed": completed, "ended": ended,
        "outcome": (final or {}).get("outcome"),
        "counts": {"1_no_suitable_candidate": count1, "2_wrong_candidate": count2,
                   "3_not_allowed": s["3_not_allowed"], "4_invalid_input": s["4_invalid_input"]},
        "telemetry": {"1_searches_with_no_result": s["1_searches_with_no_result"], "searches": s["searches"],
                      "3_not_allowed_outside_allowlist": s["3_not_allowed_outside_allowlist"],
                      "unknown_target": s["unknown_target"], "execution_error": s["execution_error"], "unclassified": s["unclassified"]},
        "blocked_calls": sum(1 for t in transcript if t["name"] in BLOCKED),
        "calls": len(transcript),
        "trace": [trace(t) for t in transcript],
        "bytes": {"tools_list": sum(r.get("reply_bytes", 0) for r in lists),
                  "schema_replies": sum(r.get("reply_bytes", 0) for r in schema),
                  "schema_replies_count": len(schema),
                  "tools_list_tools": lists[-1].get("tools_count") if lists else None,
                  "est_tokens_tools_list": sum(r.get("est_tokens", 0) for r in lists),
                  "est_tokens_schema_replies": sum(r.get("est_tokens", 0) for r in schema)},
    }
    if hasattr(driver, "usage"):
        row["api_usage"] = driver.usage()
    if keep is not None:
        keep.append({"task": task["id"], "mode": mode, "transcript": transcript, "final": final})
    shutil.rmtree(base, ignore_errors=True)  # the lab copy is scratch; the row is the record
    return row


def totals(rows):
    out = {}
    for mode in sorted({r["mode"] for r in rows}):
        rs = [r for r in rows if r["mode"] == mode]
        out[mode] = {
            "tasks": len(rs), "completed": sum(r["completed"] for r in rs),
            "counts": {k: sum(r["counts"][k] for r in rs) for k in rs[0]["counts"]},
            "blocked_calls": sum(r["blocked_calls"] for r in rs),
            "unknown_target": sum(r["telemetry"]["unknown_target"] for r in rs),
            "execution_error": sum(r["telemetry"]["execution_error"] for r in rs),
            "calls": sum(r["calls"] for r in rs),
            "ended": dict(sorted(collections.Counter(r["ended"].split(":")[0] for r in rs).items())),
            "bytes_tools_list": sum(r["bytes"]["tools_list"] for r in rs),
            "bytes_schema_replies": sum(r["bytes"]["schema_replies"] for r in rs),
            "est_tokens_tools_list": sum(r["bytes"]["est_tokens_tools_list"] for r in rs),
            "est_tokens_schema_replies": sum(r["bytes"]["est_tokens_schema_replies"] for r in rs),
        }
    return out


def text_of(result):
    """A tool result as the transcript keeps it: its text blocks, images named but not kept."""
    return [b.get("text") if b.get("type") == "text" else f"[{b.get('type')} {b.get('mimeType', '')}]" for b in result.get("content") or []]


def run_all(kernel, work, drivers_for, tasks, modes, keep=None, progress=True, log_dir=None, rows=None):
    """Every task in every mode. With log_dir, each row (rows.jsonl) and its full transcript
    (transcripts.jsonl: every call's arguments and reply text, and the driver's final answer) is
    written as its session ends, so a run that stops part way keeps what it did."""
    registry = StandInRegistry(work.shelf)
    rows = [] if rows is None else rows
    if log_dir:
        os.makedirs(log_dir, exist_ok=True)
    try:
        for mode in modes:
            for task in tasks:
                kept = []
                row = session(kernel, work, registry, task, mode, drivers_for(task), kept)
                rows.append(row)
                if keep is not None:
                    keep.extend(kept)
                if log_dir:
                    with open(os.path.join(log_dir, "rows.jsonl"), "a") as fh:
                        fh.write(json.dumps(row) + "\n")
                    k = kept[0]
                    rec = {"task": k["task"], "mode": k["mode"], "final": k["final"],
                           "calls": [{"name": t["name"], "arguments": t["arguments"], "isError": t["result"].get("isError"),
                                      "error_class": (t["result"].get("_meta") or {}).get("invntr.dev/error_class"),
                                      "reply": text_of(t["result"])} for t in k["transcript"]]}
                    with open(os.path.join(log_dir, "transcripts.jsonl"), "a") as fh:
                        fh.write(json.dumps(rec) + "\n")
                if progress:
                    c = row["counts"]
                    print(f"{mode:7s} {task['id']:28s} {'done' if row['completed'] else 'NOT ':4s} {row['ended'][:40]:40s} "
                          f"1={c['1_no_suitable_candidate']} 2={c['2_wrong_candidate']} 3={c['3_not_allowed']} 4={c['4_invalid_input']} "
                          f"calls={row['calls']} list={row['bytes']['tools_list']}B schemas={row['bytes']['schema_replies']}B", flush=True)
    finally:
        registry.close()
    return rows


# ------------------------------------------------------------------ setup

def setup(kernel, work_dir, commit, manifests=None, programs=None):
    """The shelf: manifests from `commit` (git archive) or, on a machine without the repository's
    git history, from the folder `manifests` (a copy of a shelf made by setup elsewhere; its `bin`
    folders are ignored); programs from the first of `programs` that has instruments/<name>/bin."""
    work_dir = os.path.abspath(work_dir)
    for sub in ("shelf", "template", "sessions"):
        shutil.rmtree(os.path.join(work_dir, sub), ignore_errors=True)
    os.makedirs(os.path.join(work_dir, "shelf"), exist_ok=True)
    shelf = os.path.join(work_dir, "shelf", "instruments")
    if manifests:
        shutil.copytree(manifests, shelf, ignore=lambda d, names: [n for n in names if n == "bin"])
        src = os.path.join(manifests, "..", "..", "shelf.json")
        rev = json.load(open(src))["manifests_from_commit"] if os.path.exists(src) else f"folder {manifests}"
    else:
        rev = subprocess.run(["git", "-C", ROOT, "rev-parse", commit], capture_output=True, text=True, check=True).stdout.strip()
        tar = os.path.join(work_dir, "shelf.tar")
        subprocess.run(["git", "-C", ROOT, "archive", "--format=tar", "-o", tar, rev, "instruments"], check=True)
        with tarfile.open(tar) as t:
            t.extractall(os.path.join(work_dir, "shelf"), filter="data")
        os.remove(tar)
    programs = programs or [os.path.join(ROOT, "instruments")]
    no_program, program_source = [], {}
    for n in sorted(os.listdir(shelf)):
        if not os.path.exists(os.path.join(shelf, n, "instrument.json")):
            continue  # support folders such as _lib
        b = next((os.path.join(d, n, "bin") for d in programs if os.path.isdir(os.path.join(d, n, "bin"))), None)
        if b:
            shutil.copytree(b, os.path.join(shelf, n, "bin"))
            program_source[n] = os.path.dirname(os.path.dirname(b))
        else:
            no_program.append(n)
    scratch = os.path.join(work_dir, "template-build")
    shutil.rmtree(scratch, ignore_errors=True)
    subprocess.run([kernel, "init", f"--dir={scratch}"], capture_output=True, check=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("INVNTR_", "BENCH_"))}
    env.update({"INVNTR_LAB": os.path.join(scratch, "lab"), "INVNTR_INSTRUMENTS": shelf, "INVNTR_HOME": os.path.join(work_dir, "home")})
    print("admitting every instrument (a few minutes)...", flush=True)
    r = subprocess.run([kernel, "admit", "--all", "--summary"], capture_output=True, text=True, env=env)
    summary = json.loads(r.stdout) if r.stdout.strip().startswith("{") else {"error": r.stderr[-2000:]}
    # The template keeps only the admissions: a journal would put timings into tool descriptions.
    tmpl = os.path.join(work_dir, "template")
    subprocess.run([kernel, "init", f"--dir={tmpl}"], capture_output=True, check=True)
    shutil.copy(os.path.join(scratch, "lab", "admissions.json"), os.path.join(tmpl, "lab", "admissions.json"))
    shutil.rmtree(scratch, ignore_errors=True)
    admissions = json.load(open(os.path.join(tmpl, "lab", "admissions.json")))
    version = subprocess.run([kernel, "--version"], capture_output=True, text=True).stdout.strip()
    info = {
        "manifests_from_commit": rev,
        "programs": "instruments/<name>/bin copied from a folder's last build (build output is not in git); each admission hash below covers them",
        "programs_from": {d: sum(1 for v in program_source.values() if v == d) for d in sorted(set(program_source.values()))},
        "kernel": {"file": os.path.basename(kernel), "sha256": sha256_file(kernel), "reports_version": version},
        "instruments": len([n for n in os.listdir(shelf) if os.path.exists(os.path.join(shelf, n, "instrument.json"))]),
        "admitted": len(admissions), "admit_summary": {k: summary.get(k) for k in ("line", "not_admitted")},
        "no_program": no_program,
        "admissions": {n: {"version": a.get("version"), "hash": a.get("hash")} for n, a in sorted(admissions.items())},
    }
    json.dump(info, open(os.path.join(work_dir, "shelf.json"), "w"), indent=1)
    os.makedirs(os.path.join(work_dir, "home"), exist_ok=True)
    print(f"shelf: {info['instruments']} instruments from {rev[:12]}, {info['admitted']} admitted; {summary.get('line')}")
    if no_program:
        print(f"no program built for: {', '.join(no_program)}")


# ------------------------------------------------------------------ CLI

def main():
    if len(sys.argv) < 2 or sys.argv[1] not in ("setup", "run"):
        print(__doc__.strip(), file=sys.stderr)
        sys.exit(2)
    kernel = arg("kernel")
    work_dir = arg("work")
    if not kernel or not work_dir:
        raise SystemExit("--kernel=BIN and --work=DIR are required")
    kernel = os.path.abspath(kernel)
    if sys.argv[1] == "setup":
        progs = arg("programs")
        setup(kernel, work_dir, arg("commit", "HEAD"), arg("manifests"), [os.path.abspath(p) for p in progs.split(",")] if progs else None)
        return
    import drivers
    work = Work(work_dir)
    if work.info["kernel"]["sha256"] != sha256_file(kernel):
        raise SystemExit("the shelf was admitted by a different kernel binary: run setup again with this one")
    tasks = load_tasks(arg("tasks").split(",") if arg("tasks") else None)
    modes = arg("modes", "full,compact").split(",")
    which = arg("driver", "oracle")
    model_meta = None
    if which == "oracle":
        make = lambda t: drivers.Oracle(t, work.shelf)
    elif which == "adversary":
        make = lambda t: drivers.Adversary(t, work.shelf)
    elif which == "model":
        model, effort = arg("model", drivers.DEFAULT_MODEL), arg("effort", drivers.DEFAULT_EFFORT)
        transport = drivers.https_transport()  # fails here, before any server starts, without a credential
        make = lambda t: drivers.ModelDriver(model, effort, transport)
        model_meta = {"model": model, "effort": effort, "system_prompt": drivers.SYSTEM_PROMPT}
    else:
        raise SystemExit(f"unknown driver {which}")
    log_dir = arg("log") or os.path.join(work.dir, "logs", f"{which}-{time.strftime('%Y%m%d-%H%M%S')}")
    rows, stopped = [], None
    try:
        run_all(kernel, work, make, tasks, modes, log_dir=log_dir, rows=rows)
    except Exception as e:
        if not getattr(e, "stops_run", False):
            raise
        stopped = f"{type(e).__name__}: {e}"
    info = work.info
    out = {
        "complete": stopped is None and len(rows) == len(tasks) * len(modes),
        "stopped": stopped,
        "what": "issue 9: the fixed task set with full schemas and with compact discovery (bench/selection)",
        "date": time.strftime("%Y-%m-%d"),
        "driver": which, "model": model_meta,
        "scripted": which != "model",
        "note": "scripted drivers measure the harness, not a model" if which != "model" else "a real model run",
        "kernel": work.info["kernel"], "manifests_from_commit": work.info["manifests_from_commit"],
        "instruments": info["instruments"], "admitted": info["admitted"],
        "instrument_set": {"admissions": info["admissions"], "not_admitted": info["admit_summary"].get("not_admitted"),
                           "no_program": info.get("no_program"), "programs_from": info.get("programs_from")},
        "machine": {"os": f"{platform.system()} {platform.release()}", "arch": platform.machine(), "python": platform.python_version()},
        "log_dir": log_dir,
        "registry": "stand-in on 127.0.0.1 listing exactly the shelf (see bench/selection/README.md); not the live registry",
        "max_inline_tools": CAP, "max_calls_per_task": MAX_CALLS,
        "bytes": "exact: reply_bytes from the lab's mcp_telemetry.jsonl",
        "est_tokens": "an estimate only: bytes / 4 rounded up, as the kernel writes it; no tokenizer was run",
        "rows": rows, "totals": totals(rows),
    }
    text = json.dumps(out, indent=1) + "\n"
    path = arg("out")
    if path and not out["complete"]:
        path += ".incomplete.json"  # never in the place a finished result goes
        print(f"the run stopped: {stopped}")
    if path:
        open(path, "w").write(text)
        print(f"wrote {path}")
    for mode, t in out["totals"].items():
        print(f"{mode}: {t['completed']}/{t['tasks']} completed, counts {t['counts']}, ended {t['ended']}, tools/list {t['bytes_tools_list']} B, schema replies {t['bytes_schema_replies']} B")
    if not out["complete"]:
        sys.exit(1)


if __name__ == "__main__":
    main()
