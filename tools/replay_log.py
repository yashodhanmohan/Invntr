"""Replay a use case's commands.log through the Bench's drafting instrument and compare replies.

    python3 tools/replay_log.py <run folder> [--tool MC] [--keep]

A log line `"$MC" run --cmd ...` is one call of the app's command-line tool; the `# {...}` lines
after it are the replies the app printed. Each call runs through the `bench-draft` instrument
binary (the protocol: request.json in, result.json out) in one working folder seeded with the run's
`inputs/`, so files a call saves are there for the next, as in the original replay. Replies are
compared as JSON; float fields within 1e-9 relative.

This checks that the absorbed engine reproduces the app. It does not journal: a Bench run of a
whole case goes through `bench run draft` with staged files.
"""
import json
import math
import os
import shlex
import shutil
import subprocess
import sys
import tempfile

BENCH = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(os.path.dirname(BENCH), "target", "release", "bench-draft")

run_dir = os.path.abspath(sys.argv[1])
tool = sys.argv[sys.argv.index("--tool") + 1] if "--tool" in sys.argv else "MC"
log = open(os.path.join(run_dir, "commands.log")).read().splitlines()

calls = []  # (args, [recorded replies])
for line in log:
    if line.startswith(f'"${tool}" ') and any(op in shlex.split(line, posix=True) for op in (">", "|", ";", "&&", "2>")):
        continue  # shell plumbing around the call, not a call to compare
    if line.startswith(f'"${tool}" '):
        calls.append((shlex.split(line[len(f'"${tool}" '):]), []))
    elif line.startswith("# {") and calls:
        try:
            calls[-1][1].append(json.loads(line[2:]))
        except json.JSONDecodeError:
            calls[-1][1].append(line[2:])
    elif line.startswith("# [") and calls:
        try:
            calls[-1][1].append(json.loads(line[2:]))
        except json.JSONDecodeError:
            pass

work = tempfile.mkdtemp(prefix="replay-")
if os.path.isdir(os.path.join(run_dir, "inputs")):
    shutil.copytree(os.path.join(run_dir, "inputs"), os.path.join(work, "inputs"))


def same(a, b, path=""):
    if isinstance(a, float) or isinstance(b, float):
        if isinstance(a, (int, float)) and isinstance(b, (int, float)):
            return math.isclose(a, b, rel_tol=1e-9, abs_tol=1e-12) or (path, a, b)
        return (path, a, b)
    if isinstance(a, dict) and isinstance(b, dict):
        if set(a) != set(b):
            return (path, sorted(set(a) ^ set(b)), "keys differ")
        for k in a:
            r = same(a[k], b[k], f"{path}.{k}")
            if r is not True:
                return r
        return True
    if isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            return (path, len(a), len(b))
        for i, (x, y) in enumerate(zip(a, b)):
            r = same(x, y, f"{path}[{i}]")
            if r is not True:
                return r
        return True
    return True if a == b else (path, a, b)


app = sys.argv[sys.argv.index("--app") + 1] if "--app" in sys.argv else None
app_work = tempfile.mkdtemp(prefix="replay-app-")
if os.path.isdir(os.path.join(run_dir, "inputs")):
    shutil.copytree(os.path.join(run_dir, "inputs"), os.path.join(app_work, "inputs"))
cfg = tempfile.mkdtemp(prefix="replay-cfg-")
env = {**os.environ, "XDG_CONFIG_HOME": cfg, "MASONCRAFT_CONFIG_DIR": cfg, "FORGECRAFT_CONFIG_DIR": cfg}


def parse(out):
    try:
        return [json.loads(out)]
    except json.JSONDecodeError:
        lines = []
        for l in out.splitlines():
            if l.strip():
                try:
                    lines.append(json.loads(l))
                except json.JSONDecodeError:
                    lines.append(l)
        return lines


def app_lines(args):
    p = subprocess.run([app, *args], cwd=app_work, capture_output=True, text=True, env=env)
    return p.returncode, parse(p.stdout)


total = matched = 0
app_total = app_matched = app_ok = 0
diffs = []
app_diffs = []
for n, (args, want) in enumerate(calls, 1):
    open(os.path.join(work, "request.json"), "w").write(json.dumps({"inputs": {"args": args}}))
    if os.path.exists(os.path.join(work, "result.json")):
        os.remove(os.path.join(work, "result.json"))
    subprocess.run([BIN], cwd=work, capture_output=True)
    res = json.load(open(os.path.join(work, "result.json")))
    stdout = open(os.path.join(work, "out", "stdout.txt")).read() if os.path.exists(os.path.join(work, "out", "stdout.txt")) else ""
    got = parse(stdout)
    code = 0 if "error" not in res else int(res["error"].split(":")[0].removeprefix("exit ")) if res["error"].startswith("exit ") else -1
    if app:
        # Today's app, same call: every reply, not only the pasted ones.
        if args[:1] == ["mcp"]:
            continue
        acode, a = app_lines(args)
        app_total += 1
        r = same([acode, a], [code, got])
        if r is True:
            app_matched += 1
            app_ok += acode == 0
        else:
            app_diffs.append((n, " ".join(args)[:80], r))
    # The log keeps at most the replies the replayer pasted; compare those, in order.
    for i, w in enumerate(want):
        total += 1
        g = got[i] if i < len(got) else None
        r = same(w, g)
        if r is True:
            matched += 1
        else:
            diffs.append((n, i, r))
print(f"{os.path.basename(os.path.dirname(run_dir))}: {len(calls)} calls, {matched}/{total} recorded replies identical")
for d in diffs[:15]:
    print("  call", d[0], "reply", d[1], "->", str(d[2])[:300])
if app:
    print(f"against today's app ({os.path.basename(app)}): {app_matched}/{app_total} calls give identical output, {app_ok} of them succeeding (exit 0) on both")
    for d in app_diffs[:15]:
        print("  call", d[0], d[1], "->", str(d[2])[:300])
if app:
    import filecmp
    skip = {"request.json", "result.json", "out"}
    names = sorted(set(os.listdir(work)) | set(os.listdir(app_work)))
    files = [f for f in names if f not in skip and os.path.isfile(os.path.join(work, f)) or os.path.isfile(os.path.join(app_work, f))]
    files = [f for f in files if f not in skip]
    same_files = [f for f in files if os.path.exists(os.path.join(work, f)) and os.path.exists(os.path.join(app_work, f)) and filecmp.cmp(os.path.join(work, f), os.path.join(app_work, f), shallow=False)]
    print(f"saved files identical: {len(same_files)}/{len(files)}", [f for f in files if f not in same_files])
if "--keep" in sys.argv:
    print("work folder:", work)
else:
    shutil.rmtree(work)
