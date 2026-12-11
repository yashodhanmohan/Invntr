#!/usr/bin/env python3
"""A tiny MCP server with one tool admitted while it runs. Standard library only.

It is the fixture for interop/SPEC.md. It runs no program and touches no network: every "run" is
one multiplication in this file, counted in a file so a test can tell a real run from a refusal.

    python3 mock_server.py            serve MCP on stdin/stdout (JSON lines, protocol 2025-06-18)
    python3 mock_server.py HOOK       do one test hook, then exit (HOOK is below)

The server keeps its state in the folder $INTEROP_STATE (a new temporary folder if it is unset).
The hooks change that folder from outside the session, the way another process changes a lab:

    reset    forget everything: k04 not admitted, k02 admitted, counters at 0
    admit    k04 is admitted: the next request sees it and gets run_k04
    revoke   k02 is revoked: run_k02 stays listed, but every call to it is refused
    runs     print how many runs really happened (it goes up on a run, never on a refusal)
    lists    print how many tools/list requests the server has answered

At the start the tools are run_k01 (y = 1 x), run_k02 (y = 2 x), run_k03 (y = 3 t), and two
stable tools that never change name: invntr_instruments (what exists, and what is admitted) and
invntr_run (run any admitted instrument by name). After `admit`, run_k04 (y = 4 x) is listed too.

Before it handles any message, the server looks at the state folder. If what it sees changed since
the last message, and the client has sent notifications/initialized, it first writes
notifications/tools/list_changed. So the notification arrives just before the reply to the
client's next request, as with `invntr mcp`.

MOCK_BREAK=no-notify | revoked-runs | refused-runs | no-meta breaks the server on purpose (interop/selftest.py
shows that interop/check.py catches each one).
"""
import json
import os
import sys
import tempfile

PROTOCOL = "2025-06-18"
BREAK = os.environ.get("MOCK_BREAK", "")
STATE = os.environ.get("INTEROP_STATE") or ""

# name: (k, input name). y = k * input.
BASE = {"k01": (1, "x"), "k02": (2, "x"), "k03": (3, "t")}
ADMITTED_LATER = {"k04": (4, "x")}


def path(name):
    return os.path.join(STATE, name)


def count(name, add=0):
    try:
        n = int(open(path(name)).read() or 0)
    except FileNotFoundError:
        n = 0
    if add:
        n += add
        open(path(name), "w").write(str(n))
    return n


def catalogue():
    """Every instrument the server knows, with whether it may run now."""
    cat = {name: {"k": k, "input": inp, "admitted": True} for name, (k, inp) in BASE.items()}
    if os.path.exists(path("admit")):
        cat.update({name: {"k": k, "input": inp, "admitted": True} for name, (k, inp) in ADMITTED_LATER.items()})
    if os.path.exists(path("revoke")):
        cat["k02"]["admitted"] = False
    return cat


def tools(cat):
    out = [{"name": f"run_{n}", "description": f"y = {i['k']} {i['input']}",
            "inputSchema": {"type": "object", "properties": {i["input"]: {"type": "number", "default": 1}},
                            "additionalProperties": False}} for n, i in sorted(cat.items())]
    if BREAK != "no-meta":
        out += [{"name": "invntr_instruments", "description": "Every instrument, admitted or not, with its inputs. Works when your tool list is old.",
                 "inputSchema": {"type": "object", "properties": {"instrument": {"type": "string"}}}},
                {"name": "invntr_run", "description": "Run any admitted instrument by name. Works when your tool list is old.",
                 "inputSchema": {"type": "object", "properties": {"instrument": {"type": "string"}, "inputs": {"type": "object"}},
                                 "required": ["instrument", "inputs"], "additionalProperties": False}}]
    return out


def result(body, error=False):
    return {"content": [{"type": "text", "text": json.dumps(body, sort_keys=True)}], "isError": error}


def refuse(status, error, next_tool, arguments=None):
    return result({"status": status, "error": error, "ran": False,
                   "next_step": {"tool": next_tool, "arguments": arguments or {}}}, error=True)


def run(cat, name, inputs):
    """Run one instrument, or refuse before anything runs."""
    inst = cat.get(name)
    if inst is None:
        return refuse("unknown", f"no instrument called {name}; nothing ran", "invntr_instruments")
    if not inst["admitted"] and BREAK != "revoked-runs":
        if BREAK == "refused-runs":
            count("runs", 1)  # broken on purpose: the program runs, then the call is reported refused
        return refuse("refused", f"{name} was revoked after it was admitted; nothing ran", "invntr_instruments", {"instrument": name})
    extra = sorted(set(inputs) - {inst["input"]})
    if extra:
        return refuse("invalid", f"unknown input '{extra[0]}'; allowed: {inst['input']}; nothing ran", "invntr_instruments", {"instrument": name})
    value = inputs.get(inst["input"], 1)
    if not isinstance(value, (int, float)) or isinstance(value, bool):
        return refuse("invalid", f"input '{inst['input']}' must be a number; nothing ran", "invntr_instruments", {"instrument": name})
    count("runs", 1)
    return result({"status": "ok", "instrument": name, "values": {"y": inst["k"] * value}})


def call(cat, params):
    name, args = params.get("name", ""), params.get("arguments") or {}
    if name.startswith("run_"):
        if name[4:] not in cat:
            return refuse("unknown", f"no tool called {name}; nothing ran", "invntr_instruments")
        return run(cat, name[4:], args)
    if name == "invntr_instruments" and BREAK != "no-meta":
        want = args.get("instrument")
        return result({"instruments": [{"name": n, "admission": "admitted" if i["admitted"] else "revoked",
                                        "inputs": {i["input"]: "number"}, "summary": f"y = {i['k']} {i['input']}"}
                                       for n, i in sorted(cat.items()) if want in (None, n)]})
    if name == "invntr_run" and BREAK != "no-meta":
        extra = sorted(set(args) - {"instrument", "inputs"})
        if extra or not isinstance(args.get("inputs"), dict) or not isinstance(args.get("instrument"), str):
            why = f"'{extra[0]}' is beside instrument: inputs go inside \"inputs\"" if extra else "invntr_run needs instrument (a name) and inputs (an object)"
            return refuse("invalid", f"{why}; nothing ran", "invntr_instruments")
        return run(cat, args["instrument"], args["inputs"])
    return refuse("unknown", f"no tool called {name}; nothing ran", "invntr_instruments")


def reply(msg, cat):
    method = msg.get("method")
    if method == "initialize":
        # This server speaks one version; a client asking for another gets this one and decides.
        return {"protocolVersion": PROTOCOL, "capabilities": {"tools": {"listChanged": True}},
                "serverInfo": {"name": "invntr-interop-mock", "version": "1"}}
    if method == "ping":
        return {}
    if method == "tools/list":
        count("lists", 1)
        return {"tools": tools(cat)}
    if method == "tools/call":
        return call(cat, msg.get("params") or {})
    return None


def serve():
    initialized, seen = False, None
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            msg = json.loads(line)
        except ValueError as e:
            send({"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": f"parse error: {e}"}})
            continue
        cat = catalogue()
        if initialized and seen is not None and cat != seen and BREAK != "no-notify":
            send({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
        seen = cat
        if "id" not in msg:  # a notification: nothing to answer
            initialized = initialized or msg.get("method") == "notifications/initialized"
            continue
        r = reply(msg, cat)
        if r is None:
            send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": f"method not found: {msg.get('method')}"}})
        else:
            send({"jsonrpc": "2.0", "id": msg["id"], "result": r})


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def hook(name):
    if not STATE:
        sys.exit("set INTEROP_STATE to the server's state folder first")
    os.makedirs(STATE, exist_ok=True)
    if name == "reset":
        for f in ("admit", "revoke", "runs", "lists"):
            if os.path.exists(path(f)):
                os.remove(path(f))
    elif name in ("admit", "revoke"):
        open(path(name), "w").close()
    elif name in ("runs", "lists"):
        print(count(name))
    else:
        sys.exit(f"unknown hook {name!r}: use reset, admit, revoke, runs or lists")


if __name__ == "__main__":
    if len(sys.argv) > 1:
        hook(sys.argv[1])
    else:
        if not STATE:
            STATE = tempfile.mkdtemp(prefix="invntr-interop-mock-")
            print(f"mock state folder: {STATE}", file=sys.stderr)
        serve()
