#!/usr/bin/env python3
"""Measure what Invntr's MCP tool lists cost on the wire, from a fresh lab to past the inline cap.

Usage:
    python3 tools/measure_tool_lists.py target/release/invntr [--steps=30] [--out=FILE] [--no-admit] [--no-registry] [--before=OLD_BINARY]

What it measures (bytes are exact: the length of the JSON-RPC line the client reads, without its
newline; tokens are NOT measured, only estimated as bytes / 4 rounded up, the kernel's own rule):

  (a) cold start: `invntr init` in an empty folder, then `invntr mcp --max-inline-tools=20` on that
      lab: the wall time of init, of the server's first reply (initialize) and of the first
      tools/list, and the bytes of those replies. Repeated 5 times; every time is listed.
  (b) a long session: one server with --max-inline-tools=20 stays open while instruments from the
      shelf are added one at a time (alphabetical; manifests from the git commit named in the
      output, copied out with `git archive`, so unfinished edits in the folder do not leak in; the
      programs, which are build output, from the folder's instruments/<name>/bin), each admitted with
      `invntr admit` unless --no-admit. After each one: the tools/list bytes on that server, on a
      second server with no cap (what the list would cost without --max-inline-tools), and the two
      schema fetches: `invntr_instruments` for the new instrument only, and for all of them.
  (c) the whole shelf in one lab, not admitted: tools/list with and without the cap, and the
      full `invntr_instruments` fetch.
  (d) one `invntr_registry_search` ("beam") as an MCP reply, unless --no-registry (it needs the
      network; it is retried, and recorded as not measured if the registry cannot be reached), and
      the whole record of its first result (`full: true`). With --before=OLD_BINARY, the same search
      through that older kernel too, straight after, so both replies read the registry as it is in
      the same minute (its records change as instruments are listed).

Every server-side figure is also read back from the lab's mcp_telemetry.jsonl and must agree with
what this script read on the wire; a disagreement stops the script.
"""
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tarfile
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CAP = 20


def arg(name, default=None):
    for a in sys.argv[1:]:
        if a.startswith(f"--{name}="):
            return a.split("=", 1)[1]
    return default


def flag(name):
    return f"--{name}" in sys.argv[1:]


class Server:
    """One `invntr mcp` process and a client that records every reply's size."""

    def __init__(self, binary, lab, inst, cap):
        args = [binary, "mcp"] + ([f"--max-inline-tools={cap}"] if cap else [])
        env = {**os.environ, "INVNTR_LAB": lab, "INVNTR_INSTRUMENTS": inst}
        env.pop("INVNTR_MCP_MAX_INLINE_TOOLS", None)
        self.t0 = time.perf_counter()
        self.p = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
        self.n = 0
        self.lab = lab
        self.first_reply_s = None
        init = self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "measure", "version": "0"}})
        self.first_reply_s = time.perf_counter() - self.t0
        self.init_bytes = self.last
        self.version = init["serverInfo"]["version"]
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        self.p.stdin.flush()

    def rpc(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise SystemExit("the server closed stdout")
            msg = json.loads(line)
            if "id" not in msg:
                continue  # notifications (tools/list_changed): not replies
            assert msg["id"] == self.n and "error" not in msg, msg
            self.last = len(line.rstrip("\n").encode())
            return msg["result"]

    def tools_list(self):
        r = self.rpc("tools/list")
        return self.last, len(r["tools"]), sum(1 for t in r["tools"] if t["name"].startswith("run_"))

    def call(self, tool, args):
        r = self.rpc("tools/call", {"name": tool, "arguments": args})
        return self.last, r

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=30)


def telemetry(lab):
    path = os.path.join(lab, "mcp_telemetry.jsonl")
    return [json.loads(l) for l in open(path)] if os.path.exists(path) else []


def agree(lab, event, nbytes, tool=None):
    """The newest telemetry row of this kind must hold the size the client read."""
    rows = [r for r in telemetry(lab) if r["event"] == event or (event == "call" and r["event"] in ("tool_call", "tool_error"))]
    if tool:
        rows = [r for r in rows if r.get("tool") == tool]
    got = rows[-1].get("reply_bytes") if rows else None
    if got != nbytes:
        raise SystemExit(f"telemetry disagrees with the wire: {event} {tool or ''} logged {got}, read {nbytes}")


def est(b):
    return -(-b // 4)


def git(*a):
    return subprocess.run(["git", "-C", ROOT, *a], capture_output=True, text=True).stdout.strip()


def machine():
    m = {"os": f"{platform.system()} {platform.release()}", "arch": platform.machine(), "python": platform.python_version()}
    if platform.system() == "Darwin":
        m["cpu"] = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip()
    else:
        try:
            m["cpu"] = next(l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name"))
        except (OSError, StopIteration):
            pass
    return m


def main():
    pos = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(pos) != 1:
        print(__doc__.strip(), file=sys.stderr)
        sys.exit(2)
    binary = os.path.abspath(pos[0])
    steps = int(arg("steps", "30"))
    admit = not flag("no-admit")
    work = tempfile.mkdtemp(prefix="invntr-measure-")
    commit = git("rev-parse", "HEAD")
    out = {
        "programs": "instruments/<name>/bin copied from the working folder's last build (build output is not in git); manifests from the commit below",
        "what": "Sizes of Invntr MCP tool lists and schema fetches, from tools/measure_tool_lists.py",
        "date": time.strftime("%Y-%m-%d"),
        "machine": machine(),
        "kernel": {"binary": os.path.basename(binary), "reports_version": None, "source_commit": commit,
                   "uncommitted_changes_in_src": bool(git("status", "--porcelain", "--", "src"))},
        "instruments_from_commit": commit,
        "bytes": "exact: the JSON-RPC reply line as the client reads it, without the newline",
        "est_tokens": "an estimate only: bytes / 4, rounded up; no tokenizer was run",
        "max_inline_tools": CAP,
    }

    # The shelf as committed, not as the working folder has it right now.
    shelf = os.path.join(work, "shelf")
    os.makedirs(shelf)
    tar_path = os.path.join(work, "shelf.tar")
    subprocess.run(["git", "-C", ROOT, "archive", "--format=tar", "-o", tar_path, commit, "instruments"], check=True)
    with tarfile.open(tar_path) as t:
        t.extractall(shelf, filter="data")
    shelf = os.path.join(shelf, "instruments")
    names = sorted(n for n in os.listdir(shelf) if os.path.exists(os.path.join(shelf, n, "instrument.json")))
    # The programs (instruments/<name>/bin) are build output, not in git: they come from this
    # folder's last build (`cargo build --release` in packs/, see README). Without them an
    # instrument cannot be hashed or admitted.
    for n in names:
        b = os.path.join(ROOT, "instruments", n, "bin")
        if os.path.isdir(b):
            shutil.copytree(b, os.path.join(shelf, n, "bin"))
    support = [n for n in os.listdir(shelf) if os.path.isdir(os.path.join(shelf, n)) and n not in names]

    # (a) Cold start, five times.
    cold = []
    for k in range(5):
        d = os.path.join(work, f"cold{k}")
        t0 = time.perf_counter()
        r = subprocess.run([binary, "init", f"--dir={d}"], capture_output=True, text=True)
        t_init = time.perf_counter() - t0
        assert r.returncode == 0, r.stderr
        s = Server(binary, os.path.join(d, "lab"), os.path.join(d, "instruments"), CAP)
        t1 = time.perf_counter()
        b, count, inline = s.tools_list()
        t_list = time.perf_counter() - t1
        agree(s.lab, "tools_list", b)
        s.close()
        cold.append({"init_s": round(t_init, 4), "server_first_reply_s": round(s.first_reply_s, 4), "first_tools_list_s": round(t_list, 4),
                     "initialize_bytes": s.init_bytes, "tools_list_bytes": b, "tools": count, "run_tools": inline})
        out["kernel"]["reports_version"] = s.version
    out["cold_start"] = {
        "runs": cold,
        "median": {k: statistics.median(c[k] for c in cold) for k in ("init_s", "server_first_reply_s", "first_tools_list_s")},
        "initialize_bytes": cold[0]["initialize_bytes"], "tools_list_bytes": cold[0]["tools_list_bytes"],
        "tools_list_est_tokens": est(cold[0]["tools_list_bytes"]), "tools": cold[0]["tools"],
        "not_measured": "the model's own time and tokens to read the list (no model ran); a client's own start-up; installing instruments from the registry",
    }

    # (b) A long session: instruments added one at a time.
    base = os.path.join(work, "session")
    lab, inst = os.path.join(base, "lab"), os.path.join(base, "instruments")
    subprocess.run([binary, "init", f"--dir={base}"], capture_output=True, check=True)
    for n in support:
        shutil.copytree(os.path.join(shelf, n), os.path.join(inst, n))
    capped = Server(binary, lab, inst, CAP)
    uncapped = Server(binary, lab, inst, None)
    env = {**os.environ, "INVNTR_LAB": lab, "INVNTR_INSTRUMENTS": inst}
    rows = []
    b, count, inline = capped.tools_list()
    rows.append({"instruments": 0, "added": None, "tools_list_bytes": b, "tools": count, "run_tools": inline,
                 "uncapped_tools_list_bytes": uncapped.tools_list()[0]})
    for i, name in enumerate(names[:steps], 1):
        shutil.copytree(os.path.join(shelf, name), os.path.join(inst, name))
        admitted, admit_s = None, None
        if admit:
            t0 = time.perf_counter()
            try:
                r = subprocess.run([binary, "admit", name, "--summary"], capture_output=True, text=True, env=env, timeout=600)
                admitted = r.returncode == 0 and json.loads(r.stdout).get("admitted") == 1
            except (subprocess.TimeoutExpired, json.JSONDecodeError):
                admitted = False
            admit_s = round(time.perf_counter() - t0, 2)
        b, count, inline = capped.tools_list()
        agree(lab, "tools_list", b)
        ub = uncapped.tools_list()[0]
        one, one_r = capped.call("invntr_instruments", {"instrument": name})
        # An instrument that cannot be hashed yet (its program, or another instrument's it uses, is
        # missing) is listed without its schema: say so rather than count it as a schema fetch.
        one_entry = json.loads(one_r["content"][0]["text"])["instruments"][0]
        one_has_schema = one_entry.get("inputs") is not None
        agree(lab, "call", one, "invntr_instruments")
        every, _ = capped.call("invntr_instruments", {})
        agree(lab, "call", every, "invntr_instruments")
        rows.append({"instruments": i, "added": name, "admitted": admitted, "admit_s": admit_s,
                     "tools_list_bytes": b, "tools": count, "run_tools": inline, "uncapped_tools_list_bytes": ub,
                     "schema_fetch_one_bytes": one, "schema_fetch_one_has_schema": one_has_schema,
                     "why_not_admitted": None if admitted is not False else (one_entry.get("error") or "see `invntr admit`"),
                     "schema_fetch_all_bytes": every})
        print(f"{i:3d} {name:24s} list {b:7d} B ({inline} run_ tools)  uncapped {ub:7d} B  one {one:6d} B  all {every:7d} B  admitted={admitted}", flush=True)
    capped.close()
    uncapped.close()
    out["long_session"] = {"steps": rows, "admission": "each instrument admitted with `invntr admit` before the list was read" if admit else "not admitted (--no-admit)"}

    # (c) The whole shelf, not admitted.
    full = os.path.join(work, "full")
    subprocess.run([binary, "init", f"--dir={full}"], capture_output=True, check=True)
    for n in os.listdir(shelf):
        if os.path.isdir(os.path.join(shelf, n)):
            shutil.copytree(os.path.join(shelf, n), os.path.join(full, "instruments", n))
    fl, fi = os.path.join(full, "lab"), os.path.join(full, "instruments")
    c = Server(binary, fl, fi, CAP)
    u = Server(binary, fl, fi, None)
    cb, ccount, _ = c.tools_list()
    ub, ucount, uinline = u.tools_list()
    every, _ = c.call("invntr_instruments", {})
    agree(fl, "call", every, "invntr_instruments")
    out["whole_shelf"] = {"instruments": len(names), "admitted": False,
                          "capped_tools_list_bytes": cb, "capped_tools": ccount,
                          "uncapped_tools_list_bytes": ub, "uncapped_tools": ucount, "uncapped_run_tools": uinline,
                          "schema_fetch_all_bytes": every,
                          "est_tokens": {"capped_tools_list": est(cb), "uncapped_tools_list": est(ub), "schema_fetch_all": est(every)}}

    # (d) One registry search, as the MCP reply; with --before, the older kernel's reply too.
    def search(server, lab, args):
        for attempt in range(4):
            nb, r = server.call("invntr_registry_search", args)
            if not r["isError"]:
                agree(lab, "call", nb, "invntr_registry_search")
                return nb, json.loads(r["content"][0]["text"])
            time.sleep(20)
        return None, None

    if flag("no-registry"):
        out["registry_search"] = {"not_measured": "--no-registry"}
    else:
        nb, body = search(c, fl, {"query": "beam"})
        if nb is None:
            out["registry_search"] = {"not_measured": "the registry could not be reached after 4 tries"}
        else:
            got = {"query": "beam", "results": len(body.get("results", [])), "reply_bytes": nb, "est_tokens": est(nb),
                   "form": "short forms (this kernel's default): name, version, summary, inputs and outputs one line each, known answers, standing, the install call"}
            names = [x["name"] for x in body.get("results", [])]
            if names:
                fb, fbody = search(c, fl, {"query": names[0], "full": True})
                if fb is not None:
                    got["one_full_record"] = {"query": names[0], "full": True, "results": len(fbody.get("results", [])), "reply_bytes": fb, "est_tokens": est(fb)}
            before = arg("before")
            if before:
                bdir = os.path.join(work, "before")
                subprocess.run([os.path.abspath(before), "init", f"--dir={bdir}"], capture_output=True, check=True)
                bs = Server(os.path.abspath(before), os.path.join(bdir, "lab"), os.path.join(bdir, "instruments"), CAP)
                bb, bbody = search(bs, os.path.join(bdir, "lab"), {"query": "beam"})
                bs.close()
                got["before"] = {"binary": os.path.basename(before), "reports_version": bs.version,
                                 "results": len(bbody.get("results", [])) if bbody else None, "reply_bytes": bb, "est_tokens": est(bb) if bb else None,
                                 "form": "the registry's raw records, known-answer cases included"}
            out["registry_search"] = got
    c.close()
    u.close()

    path = arg("out")
    text = json.dumps(out, indent=1).replace(work, "<scratch>") + "\n"  # no machine paths in the data
    if path:
        open(path, "w").write(text)
        print(f"wrote {path}")
    else:
        print(text)
    shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
