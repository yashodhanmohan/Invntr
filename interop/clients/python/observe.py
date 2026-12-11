"""What the official MCP Python SDK does when notifications/tools/list_changed arrives.

    .venv/bin/python observe.py                      # against interop/mock_server.py
    .venv/bin/python observe.py --hooks "python3 ../../invntr_hooks.py /path/to/invntr" \\
        -- python3 ../../invntr_hooks.py /path/to/invntr serve

It uses the SDK's high-level `mcp.Client` over stdio, as an application would, and never lists the
tools again unless a step says so. The out-of-band events (reset, admit, lists) are the hooks of
interop/SPEC.md. "lists" is counted by the server, so it shows every tools/list request the SDK
sent on its own, not only the ones this script asked for.

It runs twice: once with no message_handler (what the SDK does alone) and once with one (what the
SDK hands to the application). It prints one JSON object per run.
"""
import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
from importlib.metadata import version

import anyio
import mcp_types
from mcp import Client, StdioServerParameters

HERE = os.path.dirname(os.path.abspath(__file__))
MOCK = [sys.executable, os.path.join(HERE, "..", "..", "mock_server.py")]

ap = argparse.ArgumentParser()
ap.add_argument("--hooks", help="hooks command (default: the server command)")
ap.add_argument("--wait", type=float, default=1.0, help="seconds to let a notification arrive (default 1)")
ap.add_argument("server", nargs=argparse.REMAINDER)
opt = ap.parse_args()
server = (opt.server[1:] if opt.server[:1] == ["--"] else opt.server) or MOCK
hooks = shlex.split(opt.hooks) if opt.hooks else server


def hook(name, env):
    out = subprocess.run(hooks + [name], env=env, capture_output=True, text=True, check=True)
    return out.stdout.strip()


def reading(r):
    t = " ".join(c.text for c in r.content if getattr(c, "type", "") == "text")
    if r.is_error:
        return f"refused: {t[:120]}"
    try:
        return f"y = {json.loads(t)['values']['y']}"
    except (ValueError, KeyError, TypeError):
        return t[:120]


async def observe(with_handler):
    state = tempfile.mkdtemp(prefix="invntr-interop-pysdk-")
    env = {**os.environ, "INTEROP_STATE": state}
    hook("reset", env)
    lists = lambda: int(hook("lists", env))
    seen = []

    async def handler(message):
        if isinstance(message, mcp_types.ServerNotification) or hasattr(message, "method"):
            seen.append(getattr(message, "method", type(message).__name__))
        else:
            seen.append(type(message).__name__)

    o = {"sdk": "mcp (Python)", "version": version("mcp"), "python": sys.version.split()[0],
         "message_handler": with_handler}
    kw = {"message_handler": handler} if with_handler else {}
    async with Client(StdioServerParameters(command=server[0], args=server[1:], env=env), **kw) as c:
        o["protocol_version"] = c.protocol_version
        first = [t.name for t in (await c.list_tools()).tools]
        o["first_list"] = first
        o["server_lists_after_first_list_tools"] = lists()
        await c.list_tools()
        o["server_lists_after_second_list_tools_no_change"] = lists()
        hook("admit", env)
        o["remembered_run_k02_after_admission"] = reading(await c.call_tool("run_k02", {"x": 3}))
        await anyio.sleep(opt.wait)
        o["notification_reached_application"] = ("notifications/tools/list_changed" in seen) if with_handler else "no handler registered"
        o["server_lists_after_notification"] = lists()
        o["unlisted_run_k04_without_refresh"] = reading(await c.call_tool("run_k04", {"x": 3}))
        o["server_lists_after_run_k04_call"] = lists()
        o["remembered_run_k01"] = reading(await c.call_tool("run_k01", {"x": 3}))
        again = [t.name for t in (await c.list_tools()).tools]
        o["application_list_tools_after_change_has_run_k04"] = "run_k04" in again
        o["server_lists_at_end"] = lists()
    o["handler_saw"] = seen
    shutil.rmtree(state, ignore_errors=True)
    return o


async def main():
    for with_handler in (False, True):
        print(json.dumps(await observe(with_handler), indent=1))


anyio.run(main)
