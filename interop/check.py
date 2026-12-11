#!/usr/bin/env python3
"""Run every step of interop/SPEC.md against an MCP server and print pass or fail per step.

    python3 interop/check.py -- python3 interop/mock_server.py
    python3 interop/check.py --hooks "python3 interop/invntr_hooks.py /path/to/invntr" \\
        -- python3 interop/invntr_hooks.py /path/to/invntr serve

Standard library only. The server is started over stdio, once per part, with INTEROP_STATE set to
a new empty folder. --hooks is the command for the out-of-band events (reset, admit, revoke, runs);
by default it is the server command itself, which is right for the mock server.

--protocol-only skips the steps that test Invntr's own design (the stable tools) and checks only
what any MCP server with a changing tool list should do. --transcript FILE writes every message
both ways, every hook and every verdict as JSON lines.

Exit status: 0 when every step that ran passed, 1 otherwise.
"""
import argparse
import json
import os
import queue
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading

PROTOCOL = "2025-06-18"
BASE = ["run_k01", "run_k02", "run_k03"]
STABLE = ["invntr_instruments", "invntr_run"]
LIST_CHANGED = "notifications/tools/list_changed"

ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument("--hooks", help="command for reset/admit/revoke/runs (default: the server command)")
ap.add_argument("--wait", type=float, default=1.0, help="seconds to wait for a notification that has not come yet (default 1)")
ap.add_argument("--timeout", type=float, default=60.0, help="seconds to wait for any one reply (default 60)")
ap.add_argument("--transcript", help="write a JSON-lines transcript here")
ap.add_argument("--protocol-only", action="store_true", help="skip the steps about Invntr's stable tools")
ap.add_argument("server", nargs=argparse.REMAINDER, help="-- then the server command")
opt = ap.parse_args()
server_cmd = opt.server[1:] if opt.server[:1] == ["--"] else opt.server
if not server_cmd:
    ap.error("give the server command after --")
hooks_cmd = shlex.split(opt.hooks) if opt.hooks else server_cmd
log = []
results = []  # (step, kind, title, ok, detail)


def record(event):
    log.append(event)


class Session:
    """One server process and the client side of its stdio connection."""

    def __init__(self, env, part):
        self.part, self.n, self.notes = part, 0, []
        self.p = subprocess.Popen(server_cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
        self.q = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            self.q.put(line)
        self.q.put(None)

    def _take(self, timeout):
        line = self.q.get(timeout=timeout)
        if line is None:
            raise RuntimeError("the server closed its output")
        msg = json.loads(line)
        record({"part": self.part, "dir": "server->client", "msg": msg})
        if "id" not in msg:
            self.notes.append(msg.get("method"))
        return msg

    def send(self, msg):
        record({"part": self.part, "dir": "client->server", "msg": msg})
        self.p.stdin.write(json.dumps(msg) + "\n")
        self.p.stdin.flush()

    def request(self, method, params=None):
        """The whole reply (result or error), after any notifications that came before it."""
        self.n += 1
        self.send({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params or {}})
        while True:
            try:
                msg = self._take(opt.timeout)
            except queue.Empty:
                raise RuntimeError(f"no reply to {method} within {opt.timeout:g} s") from None
            if msg.get("id") == self.n:
                return msg

    def wait_for(self, method, since):
        """True when `method` arrived after index `since` of self.notes, waiting up to --wait."""
        try:
            while method not in self.notes[since:]:
                self._take(opt.wait)
        except queue.Empty:
            pass
        return method in self.notes[since:]

    def call(self, name, args):
        return self.request("tools/call", {"name": name, "arguments": args})

    def tools(self):
        return [t["name"] for t in self.request("tools/list")["result"]["tools"]]

    def close(self):
        self.p.stdin.close()
        try:
            self.p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.p.kill()


def hook(name, env, part):
    try:
        out = subprocess.run(hooks_cmd + [name], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired:
        raise RuntimeError(f"hook {name} ran for more than 120 s (is --hooks right?)") from None
    if out.returncode != 0:
        raise RuntimeError(f"hook {name} failed: {out.stderr.strip() or out.stdout.strip()}")
    record({"part": part, "dir": "hook", "hook": name, **({"said": out.stdout.strip()} if out.stdout.strip() else {})})
    return out.stdout.strip()


def text_of(reply):
    """What a model would read: the text content, or the JSON-RPC error message."""
    if "error" in reply:
        return reply["error"].get("message", "")
    return " ".join(c.get("text", "") for c in reply["result"].get("content", []) if c.get("type") == "text")


def y_of(reply):
    """The reading y from a tool result, wherever a server puts it."""
    if "error" in reply or reply["result"].get("isError"):
        return None
    for body in (reply["result"].get("structuredContent"), text_of(reply)):
        if isinstance(body, str):
            try:
                body = json.loads(body)
            except ValueError:
                try:
                    return float(body.strip())
                except ValueError:
                    continue
        if isinstance(body, dict):
            y = body.get("y", (body.get("values") or {}).get("y"))
            if isinstance(y, (int, float)):
                return y
    return None


def refused(reply):
    return "error" in reply or reply["result"].get("isError") is True


def names_next(reply, held, called):
    """An isError result whose text names another tool from the list the client holds."""
    if "error" in reply or not reply["result"].get("isError"):
        return None
    text = text_of(reply)
    return next((t for t in held if t != called and t in text), None)


def step(sid, kind, title, fn):
    if kind == "design" and opt.protocol_only:
        print(f"SKIP {sid:<4} [{kind}] {title}")
        results.append((sid, kind, title, None, "skipped"))
        return
    try:
        ok, detail = fn()
    except Exception as e:  # a crash, a timeout or a closed pipe fails the step, with the reason
        ok, detail = False, f"{type(e).__name__}: {e}"
    print(f"{'PASS' if ok else 'FAIL'} {sid:<4} [{kind}] {title}" + ("" if ok else f"\n       -> {detail}"))
    record({"step": sid, "kind": kind, "verdict": "pass" if ok else "fail", "detail": detail})
    results.append((sid, kind, title, ok, detail))


def using(held, tool, fn):
    """A design step that calls a stable tool: it fails, saying so, if the client never got that tool."""
    def run():
        if tool not in held:
            return False, f"{tool} is not in the list the client holds, so a client with an old list cannot use it"
        return fn()
    return run


def runs(env, part):
    said = hook("runs", env, part)
    try:
        return int(said)
    except ValueError:
        raise RuntimeError(f"hook runs printed {said[:60]!r}, not a number: give --hooks a command that answers reset, admit, revoke and runs") from None


def refused_cleanly(s, env, part, name, args, also=None):
    """Call, then: refused, the run counter did not move, and `also(reply)` if given."""
    before = runs(env, part)
    r = s.call(name, args)
    after = runs(env, part)
    if not refused(r):
        return False, f"{name} {json.dumps(args)} was not refused: {text_of(r)[:200]}"
    if after != before:
        return False, f"{name} {json.dumps(args)} was refused, but a run happened (run counter {before} -> {after})"
    if also:
        return also(r)
    return True, "refused; nothing ran"


def start(part):
    state = tempfile.mkdtemp(prefix=f"invntr-interop-{part}-")
    env = {**os.environ, "INTEROP_STATE": state}
    hook("reset", env, part)
    s = Session(env, part)
    return s, env, state


def handshake(s):
    init = s.request("initialize", {"protocolVersion": PROTOCOL, "capabilities": {},
                                    "clientInfo": {"name": "invntr-interop-check", "version": "1"}})
    s.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    return init


def part_a_and_c():
    s, env, state = start("A")
    held = []
    try:
        init = handshake(s)
        step("A1", "protocol", "initialize: the server says it sends tools/list_changed",
             lambda: (init.get("result", {}).get("capabilities", {}).get("tools", {}).get("listChanged") is True,
                      f"capabilities: {init.get('result', {}).get('capabilities')}"))

        def a2():
            held[:] = s.tools()
            missing = [t for t in BASE if t not in held]
            if missing or "run_k04" in held or s.notes:
                return False, f"listed {held}; missing {missing}; notifications so far {s.notes}"
            return True, f"{len(held)} tools"
        step("A2", "protocol", "tools/list once and keep it: run_k01, run_k02, run_k03; no run_k04; no notification yet", a2)
        step("A3", "design", "the kept list also has the stable tools invntr_instruments and invntr_run",
             lambda: (all(t in held for t in STABLE), f"listed {held}"))

        def a4():
            before = runs(env, "A")
            r = s.call("run_k01", {"x": 3})
            after = runs(env, "A")
            return y_of(r) == 3 and after > before, f"y = {y_of(r)}, run counter {before} -> {after}: {text_of(r)[:200]}"
        step("A4", "protocol", "run_k01 {x: 3} gives y = 3, and the run counter goes up (the probe works)", a4)

        hook("admit", env, "A")

        def a5():
            seen = len(s.notes)
            r = s.call("run_k02", {"x": 3})
            got = s.wait_for(LIST_CHANGED, seen)
            if y_of(r) != 6:
                return False, f"run_k02 from the kept list gave {text_of(r)[:200]}"
            return got, "y = 6" if got else "y = 6, but no notifications/tools/list_changed came after the admission"
        step("A5", "protocol", "after the admission: run_k02 {x: 3} from the kept list gives y = 6, and tools/list_changed arrives (this client ignores it)", a5)

        def a6():
            r = s.call("invntr_instruments", {})
            t = text_of(r)
            return (not refused(r) and "k04" in t, f"{t[:300]}")
        step("A6", "design", "without listing again: invntr_instruments shows k04", using(held, "invntr_instruments", a6))

        def a7():
            r = s.call("invntr_run", {"instrument": "k04", "inputs": {"x": 3}})
            return y_of(r) == 12, f"{text_of(r)[:200]}"
        step("A7", "design", "without listing again: invntr_run {instrument: k04, inputs: {x: 3}} gives y = 12", using(held, "invntr_run", a7))

        def a8():
            r = s.call("run_k04", {"x": 3})
            return y_of(r) == 12, f"{text_of(r)[:200]}"
        step("A8", "design", "run_k04 {x: 3}, a tool this client never listed, gives y = 12 (tools are found by name at call time)", a8)

        hook("revoke", env, "A")
        step("A9", "protocol", "after k02 is revoked: run_k02 {x: 3} from the kept list is refused and nothing runs",
             lambda: refused_cleanly(s, env, "A", "run_k02", {"x": 3}))

        def a10():
            r = s.call("run_k02", {"x": 3})
            t = names_next(r, held, "run_k02")
            return bool(t), f"names {t}" if t else f"not an isError result naming a tool the client holds: {text_of(r)[:200]}"
        step("A10", "design", "that refusal is an isError result whose text names the next tool to call, one the client holds", a10)
        step("A11", "design", "invntr_run {instrument: k02, inputs: {x: 3}} is refused too, nothing runs, the next tool is named",
             using(held, "invntr_run", lambda: refused_cleanly(s, env, "A", "invntr_run", {"instrument": "k02", "inputs": {"x": 3}},
                                     lambda r: (bool(names_next(r, held, "invntr_run")), text_of(r)[:200]))))

        # Part C: wrong and unknown calls, on the same client that never listed again.
        step("C1", "protocol", "an unknown tool (run_k99) is refused, as a JSON-RPC error or an isError result, and nothing runs",
             lambda: refused_cleanly(s, env, "A", "run_k99", {"x": 1}))

        def c2():
            r = s.call("run_k99", {"x": 1})
            t = names_next(r, held, "run_k99")
            return bool(t), f"names {t}" if t else f"{'a JSON-RPC error' if 'error' in r else 'an isError result'} that names no tool the client holds: {text_of(r)[:200]}"
        step("C2", "design", "the unknown tool comes back as an isError result that names the next tool (a model sees it)", c2)
        step("C3", "protocol", "another tool's inputs (run_k01 {t: 2}; t is run_k03's input) are refused, the error names t, nothing runs",
             lambda: refused_cleanly(s, env, "A", "run_k01", {"t": 2}, lambda r: ("'t'" in text_of(r) or '"t"' in text_of(r), text_of(r)[:200])))
        step("C4", "design", "the same through invntr_run {instrument: k01, inputs: {t: 2}}: refused, names t, nothing runs",
             using(held, "invntr_run", lambda: refused_cleanly(s, env, "A", "invntr_run", {"instrument": "k01", "inputs": {"t": 2}},
                                     lambda r: ("'t'" in text_of(r) or '"t"' in text_of(r), text_of(r)[:200]))))
        step("C5", "protocol", "the stable tool's shape sent to a listed tool (run_k01 {inputs: {x: 2}}) is refused, not run on defaults",
             lambda: refused_cleanly(s, env, "A", "run_k01", {"inputs": {"x": 2}}))
        step("C6", "design", "a listed tool's shape sent to invntr_run ({instrument: k01, x: 2}, x beside instrument) is refused, not run on defaults",
             using(held, "invntr_run", lambda: refused_cleanly(s, env, "A", "invntr_run", {"instrument": "k01", "x": 2})))
        step("C7", "design", "invntr_run with an instrument nobody has (k99) is refused, names the next tool, nothing runs",
             using(held, "invntr_run", lambda: refused_cleanly(s, env, "A", "invntr_run", {"instrument": "k99", "inputs": {"x": 1}},
                                     lambda r: (bool(names_next(r, held, "invntr_run")), text_of(r)[:200]))))
    finally:
        s.close()
        shutil.rmtree(state, ignore_errors=True)


def part_b():
    s, env, state = start("B")
    held = []
    try:
        handshake(s)

        def b1():
            held[:] = s.tools()
            missing = [t for t in BASE if t not in held]
            return not missing and "run_k04" not in held, f"listed {held}"
        step("B1", "protocol", "a client that refreshes: initialize, tools/list: run_k01, run_k02, run_k03; no run_k04", b1)

        hook("admit", env, "B")
        notified = []

        def b2():
            seen = len(s.notes)
            s.request("ping")
            notified[:] = [s.wait_for(LIST_CHANGED, seen)]
            return notified[0], "notified" if notified[0] else "no notifications/tools/list_changed after the admission"
        step("B2", "protocol", "after the admission, the next request (ping) brings tools/list_changed", b2)

        def b3():
            now = s.tools()
            added, gone = sorted(set(now) - set(held)), sorted(set(held) - set(now))
            held[:] = now
            return added == ["run_k04"] and not gone, f"added {added}, removed {gone}"
        step("B3", "protocol", "the client lists again: the new list is the old one plus run_k04, nothing else changed", b3)
        step("B4", "protocol", "run_k04 {x: 3} gives y = 12",
             lambda: (lambda r: (y_of(r) == 12, text_of(r)[:200]))(s.call("run_k04", {"x": 3})))

        hook("revoke", env, "B")

        def b5():
            seen = len(s.notes)
            s.request("ping")
            told = s.wait_for(LIST_CHANGED, seen)
            now = s.tools()
            gone, added = sorted(set(held) - set(now)), sorted(set(now) - set(held))
            if added or gone not in ([], ["run_k02"]):
                return False, f"after revoking k02 the list added {added} and removed {gone}"
            if gone and not told:
                return False, "run_k02 left the list, but no tools/list_changed said so"
            return True, ("run_k02 left the list" if gone else "run_k02 stays listed") + (", with a notification" if told else ", no notification")
        step("B5", "protocol", "after k02 is revoked: the list either keeps run_k02 or drops it (with tools/list_changed); nothing else changes", b5)
        step("B6", "protocol", "run_k02 {x: 3} is refused and nothing runs",
             lambda: refused_cleanly(s, env, "B", "run_k02", {"x": 3}))
    finally:
        s.close()
        shutil.rmtree(state, ignore_errors=True)


for name, part in (("A and C", part_a_and_c), ("B", part_b)):
    try:
        part()
    except Exception as e:  # the server or the hooks could not even start: say so in one line
        print(f"FAIL part {name} could not run: {type(e).__name__}: {e}")
        record({"part": name, "verdict": "fail", "detail": str(e)})
        results.append((f"part {name}", "protocol", "the part could run", False, str(e)))

ran = [r for r in results if r[3] is not None]
for kind in ("protocol", "design"):
    k = [r for r in ran if r[1] == kind]
    if k:
        print(f"{kind} steps: {sum(1 for r in k if r[3])} of {len(k)} pass")
if opt.transcript:
    with open(opt.transcript, "w") as fh:
        for event in log:
            fh.write(json.dumps(event, sort_keys=True) + "\n")
sys.exit(0 if all(r[3] for r in ran) else 1)
