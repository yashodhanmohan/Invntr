#!/usr/bin/env python3
"""The follow demo: an AI-shaped script drives the Bench over MCP while `bench-view --follow` shows
every record as it lands. For a screen recording: this terminal on one half of the screen, the
window on the other. Every frame in the window is a journalled run of a fresh demo lab; nothing
is animated that the lab did not record.

The story (a piezo harvester's spring):
  0. admit the two instruments it needs (solid, transducer) on their known answers;
  (a) model the part in 3D (solid): a 60 mm steel strip, a piezo patch, a 6 g tip mass;
  (b) a deliberate units mistake: the strip's length in millimetres fed into an input that wants
      metres; the kernel refuses it before anything runs and says the fix; the fix is accepted and
      the beam lands in 3D, bent and coloured by strain (transducer);
  (c) a tolerance sweep: 120 builds with the strip's thickness and length drawn from their
      tolerances; the histogram fills as the members land;
  (d) a claim tied to the sweep's reading, evaluated on the record;
  (e) bench_publish writes the study as one page, and it is opened.

Usage: python3 tools/demo_follow.py [LAB_DIR] [--pace S] [--step] [--no-window] [--no-open]
         [--bench PATH] [--view PATH] [--size 1280x720] [--style hologram] [--jobs 2] [--count 120]
         [--view-arg ARG]...   (extra flags for bench-view, e.g. --view-arg=--snap-dir=DIR)
LAB_DIR defaults to <bench>/lab/demo-follow/<date-time> (inside the git-ignored lab/). It must be
new: the script refuses a folder that already holds a journal, and the main lab.
"""
import argparse
import datetime
import json
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
BENCH = os.path.dirname(HERE)


def default_bench():
    for p in [os.environ.get("BENCH_BIN"), os.path.join(BENCH, "target/release/invntr"), os.path.join(BENCH, "target/release/bench"),
              os.path.join(BENCH, "lab/agents/master/target/release/bench")]:
        if p and os.path.exists(p):
            return p
    return "bench"


def default_view():
    for p in [os.environ.get("BENCH_VIEW"), os.path.join(BENCH, "target/release/bench-view"),
              os.path.join(BENCH, "lab/agents/follow/target/release/bench-view")]:
        if p and os.path.exists(p):
            return p
    return "bench-view"


ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
ap.add_argument("lab", nargs="?", help="a new folder for the demo lab")
ap.add_argument("--pace", type=float, default=5.0, help="seconds to hold each step on screen (default 5)")
ap.add_argument("--step", action="store_true", help="wait for Enter before each step (for narrating live)")
ap.add_argument("--no-window", action="store_true", help="do not open bench-view (it is already open)")
ap.add_argument("--no-open", action="store_true", help="do not open the published page")
ap.add_argument("--bench", default=default_bench())
ap.add_argument("--view", default=default_view())
ap.add_argument("--instruments", default=os.path.join(BENCH, "instruments"))
ap.add_argument("--size", default="1280x720", help="the window's size in points (1280x720, 1920x1080)")
ap.add_argument("--style", default="hologram")
ap.add_argument("--jobs", type=int, default=2, help="sweep members run at once (2: the histogram fills over ~30 s)")
ap.add_argument("--count", type=int, default=120, help="builds drawn in the tolerance sweep")
ap.add_argument("--view-arg", action="append", default=[], help="extra flag for bench-view (repeatable)")
args = ap.parse_args()

# --------------------------------------------------------------------------------------------
# The lab: new, and never the main one.

lab = os.path.abspath(args.lab or os.path.join(BENCH, "lab", "demo-follow", datetime.datetime.now().strftime("%Y%m%d-%H%M%S")))
main_lab = os.path.realpath(os.path.join(BENCH, "lab"))
if os.path.realpath(lab) == main_lab:
    sys.exit(f"demo_follow: {lab} is the main lab; give a new folder")
if os.path.exists(os.path.join(lab, "journal.jsonl")):
    sys.exit(f"demo_follow: {lab} already holds a journal; the demo starts from a fresh lab (give a new folder)")
os.makedirs(lab, exist_ok=True)
env = {**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": os.path.abspath(args.instruments)}
main_journal = os.path.join(main_lab, "journal.jsonl")
main_lines = sum(1 for _ in open(main_journal)) if os.path.exists(main_journal) else None


def say(title, *lines):
    print()
    print(f"\033[1m{title}\033[0m")
    for l in lines:
        print(f"  {l}")
    sys.stdout.flush()


def hold(what="next step"):
    if args.step:
        input(f"\033[2m  [Enter] {what}\033[0m ")
    else:
        time.sleep(args.pace)


# --------------------------------------------------------------------------------------------
# MCP, the way an AI client speaks it (newline-delimited JSON-RPC 2.0, as tests/e2e.py).

proc = subprocess.Popen([args.bench, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
next_id = [0]


def rpc(method, params=None):
    next_id[0] += 1
    proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": next_id[0], "method": method, "params": params or {}}) + "\n")
    proc.stdin.flush()
    while True:
        line = proc.stdout.readline()
        if not line:
            sys.exit("demo_follow: the Bench's MCP server closed")
        msg = json.loads(line)
        if "id" not in msg:
            continue  # notifications
        if msg["id"] != next_id[0]:
            continue
        if "error" in msg:
            sys.exit(f"demo_follow: {method}: {msg['error']}")
        return msg["result"]


def call(tool, **a):
    r = rpc("tools/call", {"name": tool, "arguments": a})
    text = r["content"][0]["text"]
    try:
        body = json.loads(text)
    except ValueError:
        body = text
    return body, r["isError"]


init = rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "demo_follow", "version": "1"}})
proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
proc.stdin.flush()
tools = {t["name"] for t in rpc("tools/list")["tools"]}
need = {"run_solid", "run_transducer", "bench_selftest", "bench_sweep", "bench_study", "bench_claim", "bench_publish"}
if need - tools:
    sys.exit(f"demo_follow: this bench lacks {', '.join(sorted(need - tools))}; use a kernel built with claims and publish (--bench)")

# --------------------------------------------------------------------------------------------
# The window.

window = None
if not args.no_window:
    cmd = [args.view, "--lab", lab, "--instruments", env["BENCH_INSTRUMENTS"], "--bench", args.bench,
           "--follow", "--present", "--size", args.size, "--style", args.style] + args.view_arg
    # The window gets no stdin: it must not hold this terminal's input (Enter is for the steps).
    window = subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL)
    say("The window is open: bench-view --follow --present",
        f"lab: {lab}",
        "Put this terminal on the LEFT half of the screen and the Bench window on the RIGHT half.",
        "Start the screen recording now.")
    hold("start the demo") if args.step else time.sleep(max(args.pace, 4.0))

STUDY = "Harvester spring (demo)"
runs = {}

# 0. Admission ---------------------------------------------------------------------------------
say("STEP 0 of 5 - the lab checks its instruments",
    "The AI asks the Bench to admit the two instruments it needs: solid (3D models) and transducer",
    "(a piezo cantilever). Each runs its known-answer cases; only then may it run at all.",
    "In the window: one line per instrument, counting the known answers as they pass.")
for name in ["solid", "transducer"]:
    r, err = call("bench_selftest", instrument=name)
    cases = r.get("cases", []) if isinstance(r, dict) else []
    print(f"  {name}: {'admitted' if not err else 'NOT admitted'}, {sum(c['pass'] for c in cases)} of {len(cases)} known answers passed")
    if err:
        sys.exit(f"demo_follow: {name} was not admitted: {json.dumps(r)[:400]}")
hold()

# (a) The part in 3D ---------------------------------------------------------------------------
MODEL = {
    "name": "harvester spring",
    "parameters": {"L": 60, "W": 10, "T": 0.5},
    "parts": {
        "clamp": {"density_g_cm3": 2.7, "finish": [0.9, 0.35], "features": [{"op": "box", "size": [14, 16, 12], "corner": [-14, -3, -5.75]}]},
        "strip": {"density_g_cm3": 7.85, "finish": [1.0, 0.25], "features": [{"op": "box", "size": ["L", "W", "T"], "corner": [0, 0, 0]}]},
        "patch": {"density_g_cm3": 7.8, "color": [60, 60, 64], "finish": [0.2, 0.5], "features": [{"op": "box", "size": [30, 10, 0.3], "corner": [2, 0, "T"]}]},
        "tip_mass": {"density_g_cm3": 7.85, "finish": [1.0, 0.3], "features": [{"op": "box", "size": [8, 12, 8], "corner": ["L-4", -1, -3.75]}]},
    },
}
say("STEP 1 of 5 - (a) the part, in 3D",
    "The AI models the spring of a vibration harvester: a 60 x 10 x 0.5 mm steel strip in a clamp,",
    "a piezo patch on it and a tip mass at its end (instrument: solid).")
r, err = call("run_solid", model=MODEL)
runs["solid"] = r["run"]
v = r.get("values", {})
print(f"  {r['run']} {r['status']}: total mass {v.get('total_mass_g', 0):.2f} g, strip {v['parts']['strip']['size_mm'][0]:.0f} mm long, "
      f"tip mass {v['parts']['tip_mass']['mass_g']:.2f} g")
print("  In the window: the part flies in, in the hologram look; the ticker says what landed.")
hold()

# (b) A units mistake, refused, then fixed -----------------------------------------------------
S = runs["solid"]
PATCHES = [{"name": "pzt", "material": "PZT-5A", "thickness_m": 0.0003, "width_m": 0.01, "length_m": 0.03, "start_m": 0.002}]
BEAM = dict(beam_E_Pa=2e11, beam_thickness_m=0.0005, beam_width_m=0.01, beam_density_kg_per_m3=7850, patches=PATCHES,
            tip_mass_kg=f"@{S}:parts.tip_mass.mass_kg")
say("STEP 2 of 5 - (b) a units mistake, refused",
    "The AI passes the strip's length from the 3D model to the beam calculation. The model says",
    "60 (millimetres); the beam's input length_m wants metres. The AI writes the reference as it is.")
r, err = call("run_transducer", length_m=f"@{S}:parts.strip.size_mm.0", **BEAM)
runs["refused"] = r["run"]
print(f"  {r['run']} {r['status'].upper()} before anything ran:")
print(f"  {r.get('error', '')}")
print("  In the window: the refusal is shown, not skipped, in red, with the exact fix the kernel gives.")
hold("the fix")
say("        the fix, accepted",
    f"The AI writes what the kernel said: \"@{S}:parts.strip.size_mm.0 as m\" (60 mm is 0.06 m).")
r, err = call("run_transducer", length_m=f"@{S}:parts.strip.size_mm.0 as m", **BEAM)
runs["beam"] = r["run"]
v = r.get("values", {})
f0 = v.get("sc_frequency_Hz")
print(f"  {r['run']} {r['status']}: first resonance {f0:.2f} Hz (short circuit), {v.get('oc_frequency_Hz', 0):.2f} Hz open circuit, "
      f"coupling k2 {v.get('coupling_k2', 0):.4f}")
for u in r.get("units", []):
    print(f"  unit check: {u.get('ref')} -> {u.get('input')}: {u.get('status')}")
print("  In the window: the beam lands in 3D, bent in its first mode and coloured by strain.")
call("bench_study", name=STUDY, runs=[runs["solid"], runs["refused"], runs["beam"]],
     note="A vibration harvester's spring: its 3D model, its first resonance, and how much that moves with the strip's tolerances (the follow demo).")
hold()

# (c) A sweep that fills live ------------------------------------------------------------------
lo, hi = round(f0 * 0.95, 2), round(f0 * 1.05, 2)
say("STEP 3 of 5 - (c) a tolerance sweep, filling live",
    f"The AI asks: if {args.count} springs are built, the strip 0.5 mm thick give or take 10 micrometres and",
    "60 mm long give or take 0.3 mm, how many still resonate within 5 % of the design?",
    f"Criterion: {lo} to {hi} Hz. Every build is an ordinary journalled run.",
    "In the window: the histogram fills as each build lands.")
r, err = call("bench_sweep", instrument="transducer", base_run=runs["beam"],
              random={"beam_thickness_m": {"normal": [0.0005, 0.00001]}, "length_m": {"normal": [0.06, 0.0003]}},
              count=args.count, seed=1, collect=["sc_frequency_Hz"], within=[{"path": "sc_frequency_Hz", "min": lo, "max": hi}],
              jobs=args.jobs, study=STUDY)
runs["sweep"] = r["run"]
v = r.get("values", {})
frac = v.get("criterion", {}).get("fraction")
st = v.get("stats", {}).get("sc_frequency_Hz", {})
print(f"  {r['run']} {r['status']}: {v.get('completed')} of {v.get('members')} builds finished; "
      f"{100 * frac:.0f} % within the band; 5-95 % range {st.get('p5', 0):.2f} to {st.get('p95', 0):.2f} Hz")
hold()

# (d) A claim ----------------------------------------------------------------------------------
say("STEP 4 of 5 - (d) a claim, checked on the record",
    "The AI states what the design promises, tied to one reading of one run: at least 90 % of builds",
    "resonate within 5 % of the design. The kernel evaluates it at once.")
r, err = call("bench_claim", study=STUDY, run=runs["sweep"], reading="criterion.fraction", at_least=0.9,
              text=f"At least 90 % of springs built to tolerance resonate within 5 % of the design ({lo} to {hi} Hz).")
runs["claim"] = r["run"]
print(f"  {r['run']} {r['status']}: the claim {'holds' if r.get('values', {}).get('holds') else 'FAILS'} on the record "
      f"(the sweep's share: {r.get('values', {}).get('value')})")
print("  In the window: the claim, its run and its reading, and whether it holds.")
hold()

# (e) Publish ----------------------------------------------------------------------------------
page = os.path.join(lab, "harvester-spring.html")
say("STEP 5 of 5 - (e) one page where every number opens its receipt",
    "The AI publishes the study: one self-contained HTML page; click any number to see the run that",
    "made it, the unit check of every hop, and the known answers behind each instrument.")
r, err = call("bench_publish", study=STUDY, out=page)
size = os.path.getsize(page) if os.path.exists(page) else 0
print(f"  {page} ({size / 1e6:.1f} MB){'' if not err else ': ' + json.dumps(r)[:300]}")
if not args.no_open and size:
    subprocess.run(["open", page], check=False)
    print("  Opened in the browser.")

say("Done.", f"Runs: {', '.join(f'{k} {v}' for k, v in runs.items())}", f"Lab: {lab}")
proc.stdin.close()
proc.wait(timeout=30)
if main_lines is not None:
    after = sum(1 for _ in open(main_journal))
    print(f"  Main lab untouched: {main_lines} journal lines before, {after} after." if after == main_lines else
          f"  WARNING: the main lab's journal changed during the demo ({main_lines} -> {after} lines): another process wrote to it.")
if window is not None:
    print("  The window stays open; close it when the recording ends.")
