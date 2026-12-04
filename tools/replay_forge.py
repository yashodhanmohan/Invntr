"""Replay a ForgeCraft use case's commands.log through today's ForgeCraft and through the Bench.

    python3 tools/replay_forge.py <case id> [--keep]

The ForgeCraft replays ran on JARVIS through a wrapper: each log line is a shell string with
JARVIS paths. This unwraps it, maps the run folder to a local work folder (seeded with the case's
inputs), runs `mkdir -p` and `cp` as written, and runs every `forgecraft-cli` call twice: with
today's `forgecraft-cli`, and through the Bench's `bench-draft` instrument (request.json in,
result.json out). It compares output and exit code per call, then the files both saved.
"""
import filecmp
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

BENCH = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCI = os.path.dirname(BENCH)
BIN = os.path.join(SCI, "target", "release", "bench-draft")
APP = os.path.join(SCI, "target", "release", "forgecraft-cli")
case = sys.argv[1]
run = sorted(os.listdir(os.path.join(SCI, "use-cases", "runs", case)))[0]
log = open(os.path.join(SCI, "use-cases", "runs", case, run, "commands.log")).read().splitlines()

ROOTS = [rf"\$HOME/fc-replay/runs/{case}/", rf"~/fc-replay/runs/{case}/", rf"/home/[a-z]+/fc-replay/runs/{case}/"]


def unwrap(line):
    """The shell text the wrapper ran on JARVIS, or None."""
    try:
        t = shlex.split(line, comments=True)
    except ValueError:
        return None
    if not t or not (t[0] in ("$FJ", "$J", "forge-jx") or t[0].endswith("forge-jx")) or len(t) < 2 or t[1].startswith("--rsync"):
        return None
    text = " ".join(t[1:])
    for r in ROOTS:
        text = re.sub(r, "", text)
    text = re.sub(r"\bW=[^;&]*;\s*", "", text).replace("$W/", "work/")
    text = re.sub(r"cd [^;&]*&&\s*", "", text)
    return text


steps = []  # ("cli", args) | ("sh", argv)
for line in log:
    if "forgecraft-cli" not in line and " cp " not in line and "mkdir" not in line:
        continue
    text = unwrap(line)
    if not text:
        continue
    lex = shlex.shlex(text, posix=True, punctuation_chars=";&|>()")
    lex.whitespace_split = True
    words, cmds = list(lex), [[]]
    for w in words:
        if w in (";", "&&", "||", "&", "|", "(", ")"):
            cmds.append([])
        else:
            cmds[-1].append(w)
    for c in cmds:
        if ">" in c:  # output redirect: keep the call, drop the redirect
            c = c[: c.index(">")]
        if c[:1] == ["forgecraft-cli"] and len(c) > 1 and c[1] not in ("--help", "help", "mcp") and "--help" not in c:
            steps.append(("cli", c[1:]))
        elif c[:2] == ["mkdir", "-p"] or c[:1] == ["cp"]:
            steps.append(("sh", c))

work = {k: tempfile.mkdtemp(prefix=f"replay-{case}-{k}-") for k in ("app", "bench")}
for w in work.values():
    shutil.copytree(os.path.join(SCI, "use-cases", "cases", case, "inputs"), os.path.join(w, "inputs"))
    os.makedirs(os.path.join(w, "out"), exist_ok=True)
cfg = tempfile.mkdtemp(prefix="replay-cfg-")
env = {**os.environ, "XDG_CONFIG_HOME": cfg, "FORGECRAFT_CONFIG_DIR": cfg}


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


calls = same = both_ok = 0
diffs = []
for kind, argv in steps:
    if kind == "sh":
        for w in work.values():
            subprocess.run(argv, cwd=w, capture_output=True)
        continue
    calls += 1
    a = subprocess.run([APP, *argv], cwd=work["app"], capture_output=True, text=True, env=env)
    w = work["bench"]
    json.dump({"inputs": {"args": argv}}, open(os.path.join(w, "request.json"), "w"))
    for f in ("result.json", "out/stdout.txt"):
        if os.path.exists(os.path.join(w, f)):
            os.remove(os.path.join(w, f))
    subprocess.run([BIN], cwd=w, capture_output=True, env=env)
    res = json.load(open(os.path.join(w, "result.json")))
    bout = open(os.path.join(w, "out", "stdout.txt")).read() if os.path.exists(os.path.join(w, "out", "stdout.txt")) else ""
    bcode = 0 if "error" not in res else (int(res["error"].split(":")[0][5:]) if res["error"].startswith("exit ") else -1)
    ga, gb = [a.returncode, parse(a.stdout)], [bcode, parse(bout)]
    if ga == gb:
        same += 1
        both_ok += a.returncode == 0
    else:
        diffs.append((calls, " ".join(argv)[:110], json.dumps(ga)[:300], json.dumps(gb)[:300]))
print(f"{case}: {calls} forgecraft-cli calls, {same} identical in today's ForgeCraft and the Bench, {both_ok} of them succeeding (exit 0) on both")
for d in diffs[:12]:
    print(f"  call {d[0]}: {d[1]}\n    app:   {d[2]}\n    bench: {d[3]}")


def files(root):
    out = set()
    for dp, _, fs in os.walk(root):
        for f in fs:
            rel = os.path.relpath(os.path.join(dp, f), root)
            if not rel.startswith("inputs/") and rel not in ("request.json", "result.json", "out/stdout.txt"):
                out.add(rel)
    return out


fa, fb = files(work["app"]), files(work["bench"])
both = sorted(fa & fb)
eq = [f for f in both if filecmp.cmp(os.path.join(work["app"], f), os.path.join(work["bench"], f), shallow=False)]
print(f"saved files: {len(eq)}/{len(both)} identical; only in app: {sorted(fa - fb)}; only in bench: {sorted(fb - fa)}")
print("  differ:", [f for f in both if f not in eq])
if "--keep" in sys.argv:
    print("work:", work)
else:
    for w in work.values():
        shutil.rmtree(w)
