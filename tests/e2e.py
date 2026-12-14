"""End-to-end acceptance test for the Bench, driven the way an AI drives it: through MCP.

One `bench mcp` process stays open for the whole test. The test proves:
  1. instruments are refused until their selftest passes;
  2. runs are journalled, chain (@run/file) and replay to identical outputs;
  3. bad inputs come back with an error that says what to change;
  4. an instrument dropped into the folder while the server runs appears without a restart,
     with a tools/list_changed notification;
  5. editing an instrument's files revokes its admission until the selftest passes again;
  6. the human page is written;
  7. sweeps (grid, seeded random, dotted and wildcard paths, statistics, criterion, failed members
     counted), stale runs (changed instrument, fed by a stale run), and study reports;
  8. units of references (@run:key): checked, converted on request (as <unit>), refused before
     the run on a mismatch, recorded per reference, shown in reports;
 16. the same client follows a refusal's next step (issue #8) without reading prose; every result
     carries the catalogue version; the telemetry records exact reply sizes and failure classes
     (issues #13, #9), and tools/telemetry_summary.py counts them.
 12-15. a stale client (issue #7): a second server with --max-inline-tools=20 and 20 admitted
     instruments, and a client that lists its tools once and ignores tools/list_changed. A 21st
     instrument is admitted; the cached run_<name> still runs, the new one runs through invntr_run;
     revoked, unknown, un-admitted and wrong-input calls are refused with the next tool named and
     nothing run; the lab's current version and schema decide every call, not the client's memory.
 17. build records (issue #3): a run record shows the compiler, target, target features, flags and
     libm version that made the program (built by the kernel, or by cargo and then recorded the way
     packs/install.sh does), and what no record can say; a record changes no instrument hash;
     invntr agree names build differences but never counts them as a disagreement; a run from
     before build records still agrees and replays.

 18. a session's allowlist (issue #10): `invntr mcp --allow=...` shows the whole catalogue, marks
     each instrument callable or not, and refuses every way of making an instrument off the list do
     something (run, invntr_run, selftest, sweep, calibrate, replay, install, verify, recipe,
     published replays, review) before its program runs, as its own class with a next step the
     session may take; a bad list stops the server instead of allowing everything.
 19. registry search over MCP (issue #13's measurement): short forms by default, the whole record
     of one instrument on request, against a stand-in registry on this machine.
 20. a refusal as a known answer (issue #5): a case with "expect_refusal" passes only when the
     instrument itself refuses with that reason; answering, crashing or another reason fails it;
     refusal cases alone are never enough; challenges never start from a refusal case.
 21. one admission register, many writers (issue #11, first step): admissions by many processes at
     once all land and a reader never meets half a file; a sweep whose instrument is replaced by a
     new version while it runs records each member with the version of the files it was
     fingerprinted with, and runs one version (issue #11, rule 10): the members after the change
     are refused with a message naming both versions, whether the new files are admitted or not.
 22. a run whose files change between the gate and the end of its program (issue #38): replaced by
     an admitted version or a never-admitted one while the program runs, or after the gate but
     before the program reads them; each such run is failed, and none of its readings reaches the
     record, a sweep's table, the study, the store or a published page; the members after it are
     refused (one version per sweep).
 23. an instrument's folder must be closed (issue #42): compiled Python in any spelling, a
     symbolic link to a script, a file in a folder the fingerprint skips, or anything that could
     stand in for a shared file it names is refused, with a record naming it (CLI and MCP, with its
     own reason and a next step that does not loop); a sweep is one refused record; such a folder
     is not admitted and cannot be submitted; deleted, the admitted files run again; each planted
     shape is first run by plain python3 to show whether it loads on this machine; bytecode kept
     under a PYTHONPYCACHEPREFIX set where the kernel starts is not read; a Python file named
     outside the folder is refused; a named pipe is refused before anything opens it, and the
     listing does not wait on one; an editor's lock file and a .venv get advice a person can follow;
     nothing planted reaches the lab.
 25. a calibration runs one version (issue #11, rule 10): its files replaced by a new, admitted
     version while a trial runs; that trial is failed, every later trial is refused with a message
     naming both versions, none runs the new files, and the fit and its record keep the first.
 26. prebuilt shelf: zero-cargo admission from $INVNTR_HOME/shelf, --allow enforcement, and
     SHA-256 verified HTTP `invntr shelf fetch`.
 27. planned upgrades, step 8 (issue #11): `invntr upgrade stage` grades a next version in a
     mirror beside the shelf and writes `next`, which the gate ignores; a failing next version
     leaves admissions.json byte for byte as it was (case D); finding F's loosened shapes are
     refused without --accept-loosened; files swapped in the source folder, on the live shelf, or
     in the paths to them (a rename, a link) while the staged selftest holds never reach what runs,
     and next's fingerprint is a hand copy's; dependents are staged with what they read; a source
     package is built in the mirror; status, withdraw, a killed stage, a hand-written next; no MCP
     tool can stage. INVNTR_E2E_OLD_KERNEL=<path> also checks an older kernel's list during staging.

Usage: python3 tests/e2e.py [path/to/bench]   (default: ../target/debug/bench)
Skips channel2d (slow) unless BENCH_E2E_FLOW=1.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
BIN = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "..", "target", "debug", "bench")

tmp = tempfile.mkdtemp(prefix="bench-e2e-")
# The run's folder (the lab, its instruments, everything the sections make) is about half a GB. A
# run that passes deletes it, unless INVNTR_E2E_KEEP=1; a run that fails or stops keeps it and says where.
KEEP_LAB = os.environ.get("INVNTR_E2E_KEEP") == "1"
lab, inst = os.path.join(tmp, "lab"), os.path.join(tmp, "instruments")
# The test installs examples/pendulum itself, as an agent would; the pack's own pendulum instrument stays out of its copy.
shutil.copytree(os.path.join(ROOT, "instruments"), inst, ignore=lambda d, names: [n for n in names if n == "__pycache__" or (d == os.path.join(ROOT, "instruments") and n == "pendulum")])
proc = subprocess.Popen([BIN, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                        env={**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": inst})
notes, passed, next_id = [], [], [0]
others = []  # further servers the test starts (the stale client's); killed with proc on a failure


def rpc(method, params=None):
    next_id[0] += 1
    proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": next_id[0], "method": method, "params": params or {}}) + "\n")
    proc.stdin.flush()
    while True:
        line = proc.stdout.readline()
        assert line, "server closed stdout"
        msg = json.loads(line)  # anything that is not JSON-RPC on stdout fails here
        if "id" not in msg:
            notes.append(msg["method"])
            continue
        assert msg["id"] == next_id[0], msg
        assert "error" not in msg, msg
        return msg["result"]


def call(tool, **args):
    r = rpc("tools/call", {"name": tool, "arguments": args})
    body = json.loads(r["content"][0]["text"]) if r["content"][0]["text"].startswith(("{", "[")) else r["content"][0]["text"]
    images = [c for c in r["content"] if c["type"] == "image"]
    return body, r["isError"], images


# INVNTR_E2E_KEEP_GOING=1: report every failed check and go on (used to show that each new check
# fails on a kernel without its change); the run still ends with a failure.
KEEP_GOING = os.environ.get("INVNTR_E2E_KEEP_GOING") == "1"
failed = []


def ok(cond, what):
    if not cond:
        print(f"FAIL: {what}")
        if KEEP_GOING:
            failed.append(what)
            return
        for p in [proc] + others:
            p.kill()
        print(f"Lab kept at {lab}")
        sys.exit(1)
    passed.append(what)
    print(f"  ok  {what}")


def tools():
    return {t["name"] for t in rpc("tools/list")["tools"]}


class Client:
    """A scripted MCP client on its own server process. It records notifications and never acts on
    them: it never lists its tools again unless the test asks, like a client that ignores
    tools/list_changed."""

    def __init__(self, args, env):
        self.p = subprocess.Popen([BIN, "mcp"] + args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
        others.append(self.p)
        self.n, self.notes = 0, []
        self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "stale-e2e", "version": "0"}})
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        self.p.stdin.flush()

    def rpc(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.p.stdout.readline()
            assert line, "server closed stdout"
            msg = json.loads(line)
            if "id" not in msg:
                self.notes.append(msg["method"])
                continue
            assert msg["id"] == self.n and "error" not in msg, msg
            self.last_bytes = len(line.rstrip("\n").encode())  # the reply as read, for the telemetry check
            return msg["result"]

    def call(self, tool, **args):
        r = self.rpc("tools/call", {"name": tool, "arguments": args})
        t = r["content"][0]["text"]
        return (json.loads(t) if t.startswith(("{", "[")) else t), r["isError"]

    def tools(self):
        return [t["name"] for t in self.rpc("tools/list")["tools"]]

    def result(self, tool, args):
        """The whole tool result (content, isError, _meta) and its text body."""
        r = self.rpc("tools/call", {"name": tool, "arguments": args})
        t = r["content"][0]["text"]
        return r, (json.loads(t) if t.startswith(("{", "[")) else t)

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


try:
    init = rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}})
    ok(init["capabilities"]["tools"]["listChanged"] is True, "server announces tools.listChanged")
    proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
    proc.stdin.flush()

    names = tools()
    ok({"run_beam", "run_plot", "run_channel2d", "invntr_selftest", "invntr_replay"} <= names, "instruments appear as tools")
    ok(not any(n.startswith("bench_") for n in names), "the tool list shows only the invntr_ names")
    ok("run_pendulum" not in names, "pendulum is not installed yet")

    body, err, _ = call("run_beam")
    ok(err and body["status"] == "refused" and "invntr_selftest" in body["hint"], "un-admitted instrument is refused, with the fix in the hint")

    for name in ["beam", "plot"] + (["channel2d"] if os.environ.get("BENCH_E2E_FLOW") else []):
        body, err, _ = call("invntr_selftest", instrument=name)
        ok(not err and body["admitted"], f"{name} passes its selftest and is admitted")

    beam, err, _ = call("run_beam", support="cantilever", load="point_end", P=2500, length=1.5)
    expect = 2500 * 1.5**3 / (3 * 200e9 * 8e-6)
    ok(not err and abs(beam["values"]["max_deflection"] - expect) < 1e-9 * expect, "beam run matches PL^3/3EI")
    ok("deflection.csv" in beam["files"], "beam run produced deflection.csv")

    body, err, _ = call("run_beam", elements=1, load="sideways")
    msgs = " ".join(body.get("errors", []))
    ok(err and body["status"] == "invalid" and "at least 2" in msgs and "must be one of" in msgs, "bad inputs: every error names the input and what is allowed")

    body, err, _ = call("run_beam", support="simply_supported", load="point_end")
    ok(err and body["status"] == "failed" and "point_mid" in body["hint"], "instrument-side error comes back with a hint")

    plot, err, images = call("run_plot", csv=f"@{beam['run']}/deflection.csv", title="Cantilever deflection")
    ok(not err and plot["values"]["points"] == 41 and images, "plot chains on the beam's file and returns the image")

    body, err, _ = call("run_plot", csv=f"@{beam['run']}/nope.csv")
    ok(err and "deflection.csv" in body["error"], "a bad file reference lists the files that exist")

    chained, err, _ = call("run_beam", length=f"@{beam['run']}:max_deflection")
    ok(not err and chained["inputs"]["length"] == beam["values"]["max_deflection"] and chained["units"][0]["status"] == "checked", "value references (@run:key) resolve, their unit checked (m into m)")
    body, err, _ = call("run_beam", P=f"@{beam['run']}:max_moment", length=1.5)
    ok(err and body["status"] == "invalid" and "N m" in body["error"] and "no conversion" in body["error"] and "values" not in body,
       "a moment (N m) into a force input (N) is refused before the run")
    body, err, _ = call("run_plot", csv=f"@{beam['run']}/deflection.csv", title=f"@{beam['run']}ax_deflection")
    ok(err and body["status"] == "invalid" and "looks like a run reference" in body["error"] and "braces" in body["error"],
       "a reference a shell mangled (no ':' after the run id) is refused, also into a text input")

    # Units of references, on a probe instrument written here: declared units (outputs.unit,
    # outputs.units patterns, inputs unit / unit_from / nested properties), names (_mm, _Hz, _m).
    probe = os.path.join(inst, "unitprobe")
    os.makedirs(probe)
    json.dump({"name": "unitprobe", "version": "0", "command": ["python3", "{dir}/run.py"],
               "inputs": {"type": "object", "properties": {
                   "length_m": {"type": "number", "default": 1}, "omega": {"type": "number", "unit": "rad/s", "default": 1},
                   "stress": {"type": "number", "unit_from": "stress_unit", "default": 1}, "stress_unit": {"type": "string", "enum": ["MPa", "ksi"], "default": "MPa"},
                   "spans_mm": {"type": "array", "default": [1]}, "material": {"type": "object", "default": {"E_Pa": 1, "density_kg_m3": 1}},
                   "blob": {"type": "object", "default": {}}, "count": {"type": "number", "default": 0},
                   "nested": {"type": "object", "properties": {"gap": {"type": "number", "unit": "mm"}}, "default": {"gap": 1}}}},
               "outputs": {"deflection": {"unit": "mm"}, "cases": {"units": {"*.gap": "mm", "*.ratio": "1"}}, "design": {"units": {"stress": {"unit_from": "stress_unit"}}}},
               "selftest": [{"name": "echo", "inputs": {"length_m": 2}, "expect": {"length_m": {"value": 2, "rel_tol": 0}}}]},
              open(os.path.join(probe, "instrument.json"), "w"))
    open(os.path.join(probe, "run.py"), "w").write(
        "import json\nr = json.load(open('request.json'))['inputs']\n"
        "r.update({'f_Hz': 5.0, 'deflection': 12.5, 'speeds_m': [1.0, 2.0, 3.0], 'E': {'E_Pa': 2e11, 'density_kg_m3': 7800.0},\n"
        "          'design': {'stress': 100.0}, 'cases': {'a': {'gap': 3.0, 'ratio': 0.5, 'stress_MPa': 100.0, 'plain': 7}}})\n"
        "json.dump({'values': r}, open('result.json', 'w'))\n")
    body, err, _ = call("invntr_selftest", instrument="unitprobe")
    ok(not err and body["admitted"], "the unit probe passes its selftest")
    p0, err, _ = call("run_unitprobe")
    P = p0["run"]
    n_before = len(open(os.path.join(lab, "journal.jsonl")).read().splitlines())
    body, err, _ = call("run_unitprobe", length_m=f"@{P}:deflection")
    ok(err and body["status"] == "invalid" and f'"@{P}:deflection as m"' in body["error"] and "values" not in body and body["units"][0]["status"] == "refused"
       and body["units"][0]["from"]["unit"] == "mm" and body["units"][0]["to"]["unit"] == "m",
       "mm into m is refused before the run, saying what to write (as m), and the refusal is journalled with its units")
    ok(len(open(os.path.join(lab, "journal.jsonl")).read().splitlines()) == n_before + 1, "the refused run is one journal record")
    conv, err, _ = call("run_unitprobe", length_m=f"@{P}:deflection as m")
    u = conv["units"][0]
    ok(not err and conv["inputs"]["length_m"] == 12.5 / 1000 and u["status"] == "converted" and u["factor"] == 0.001 and u["value"] == 12.5,
       "\"as m\" converts mm to m exactly (12.5 / 1000) and records the factor and both values")
    body, err, _ = call("run_unitprobe", omega=f"@{P}:f_Hz")
    ok(err and "angle" in body["error"] and "2 pi" in body["error"], "Hz into rad/s is refused: they differ by a cycle, not a scale")
    body, err, _ = call("run_unitprobe", omega=f"@{P}:f_Hz as rad/s")
    ok(err and "cannot be converted" in body["error"], "and \"as rad/s\" will not convert a frequency into an angular speed")
    body, err, _ = call("run_unitprobe", length_m=f"@{P}:cases.a.stress_MPa")
    ok(err and "a stress" in body["error"] and "a length" in body["error"] and "no conversion" in body["error"], "a stress into a length is refused, naming both kinds")
    r1, err, _ = call("run_unitprobe", stress=f"@{P}:cases.a.stress_MPa")
    ok(not err and r1["units"][0]["status"] == "checked" and "stress_unit" in r1["units"][0]["to"]["source"], "unit_from: an input whose unit is another input's value (MPa) is checked")
    body, err, _ = call("run_unitprobe", stress=f"@{P}:cases.a.stress_MPa", stress_unit="ksi")
    ok(err and "as ksi" in body["error"], "and with stress_unit ksi the MPa reading is refused, with \"as ksi\" offered")
    r2, err, _ = call("run_unitprobe", stress=f"@{P}:cases.a.stress_MPa as ksi", stress_unit="ksi")
    ok(not err and abs(r2["inputs"]["stress"] - 100 / 6.894757293168361) < 1e-12 and r2["units"][0]["status"] == "converted", "MPa converted to ksi on request")
    d1, _, _ = call("run_unitprobe", stress_unit="ksi")
    body, err, _ = call("run_unitprobe", stress=f"@{d1['run']}:design.stress")
    ok(err and "as MPa" in body["error"] and "unit_from" in body["units"][0]["from"]["source"] and body["units"][0]["from"]["unit"] == "ksi",
       "a reading whose unit is its own run's input (outputs units unit_from: ksi) is refused into an MPa input")
    r3, err, _ = call("run_unitprobe", count=f"@{P}:cases.a.plain")
    ok(not err and r3["units"][0]["status"] == "unchecked" and "reading:" in r3["units"][0]["why"] and "input:" in r3["units"][0]["why"],
       "a number with no unit on either side passes, recorded as unchecked with both reasons")
    r4, err, _ = call("run_unitprobe", material=f"@{P}:E", blob=f"@{P}:E")
    um = {x["input"]: x for x in r4["units"]}
    ok(not err and um["material"]["status"] == "checked" and um["material"]["counts"] == {"checked": 2, "unchecked": 0, "refused": 0}
       and um["blob"]["status"] == "unchecked" and um["blob"]["counts"]["checked"] == 0,
       "an object passed whole is checked field by field where the input names its fields, unchecked where the caller chose them")
    body, err, _ = call("run_unitprobe", spans_mm=f"@{P}:speeds_m")
    r5, err2, _ = call("run_unitprobe", spans_mm=f"@{P}:speeds_m as mm")
    ok(err and not err2 and r5["inputs"]["spans_mm"] == [1000.0, 2000.0, 3000.0], "a list of numbers is refused or converted as one (m to mm)")
    r6, err, _ = call("run_unitprobe", nested={"gap": f"@{P}:cases.a.gap"}, count=f"@{P}:cases.a.ratio")
    um = {x["input"]: x for x in r6["units"]}
    ok(not err and um["nested.gap"]["status"] == "checked" and "outputs.cases.units" in um["nested.gap"]["from"]["source"]
       and "inputs.nested.properties.gap" in um["nested.gap"]["to"]["source"] and um["count"]["status"] == "unchecked",
       "declared units inside a reading (outputs.units patterns) and inside an input (nested properties) are used")
    body, err, _ = call("run_unitprobe", length_m=f"@{P}:deflection sideways")
    ok(err and "as <unit>" in body["error"], "anything else after the key is an error that says what may follow it")
    r7, err, _ = call("run_unitprobe", length_m=f"@{P}:cases.a.stress_MPa unchecked")
    ok(not err and r7["inputs"]["length_m"] == 100.0 and r7["units"][0]["status"] == "overridden", "\"unchecked\" passes a mismatch as it is, and says so")
    rp, err, _ = call("invntr_replay", run=conv["run"])
    ok(not err and rp["identical"], "a run with a converted reference replays identically")
    tl, _, _ = call("invntr_instruments")
    ps = [i for i in rpc("tools/list")["tools"] if i["name"] == "run_unitprobe"][0]["inputSchema"]["properties"]
    ok("unit_from" not in ps["stress"] and "stress_unit" in ps["stress"]["description"] and "unit" not in ps["nested"]["properties"]["gap"],
       "MCP clients see no unit keywords in the schema; unit_from is said in the description")
    sw5, err, _ = call("invntr_sweep", instrument="unitprobe", base={"length_m": f"@{P}:deflection"}, grid={"count": [1, 2]})
    ok(err and sw5["status"] == "invalid" and "as m" in sw5["error"] and not sw5.get("members"), "a sweep whose base has a unit mismatch is refused before any member runs")
    old = dict(call("invntr_show", run=conv["run"])[0]); old.pop("units"); old["id"] = "r9001"
    with open(os.path.join(lab, "journal.jsonl"), "a") as fh:
        fh.write(json.dumps(old) + "\n")
    call("invntr_study", name="units", runs=[conv["run"], r3["run"], r7["run"], "r9001"], note="units of references")
    rep, err, _ = call("invntr_report", study="units", folder=os.path.join(tmp, "report-units"))
    text = open(os.path.join(tmp, "report-units", "report.md")).read()
    ok(not err and "Units of the references" in text and "converted x 0.001 (as m)" in text and "? not checked" in text and "passed unchecked on request" in text
       and "1 converted" in text and "made before the kernel checked units" in text,
       "the report shows each reference's unit check, the study's tally, and runs that predate the check")
    stl, err, _ = call("invntr_stale", runs=["r9001", conv["run"]])
    ok(not err and stl["checked"] == 2, "bench stale reads records with and without units")
    cli = subprocess.run([BIN, "units", "name", "stress_per_mm_MPa", "d_over_L"], capture_output=True, text=True, env={**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": inst})
    nm = json.loads(cli.stdout)
    ok(cli.returncode == 0 and nm[0]["unit"] == "MPa/mm" and nm[1]["unit"] is None, "bench units name: the convention reads stress_per_mm_MPa and refuses to guess d_over_L")

    for run in (beam["run"], plot["run"]):
        body, err, _ = call("invntr_replay", run=run)
        ok(not err and body["identical"], f"replay of {run} is bit-identical")

    # 4. Runtime add: drop a new instrument in while the server runs.
    shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), os.path.join(inst, "pendulum"))
    names = tools()
    ok("run_pendulum" in names, "pendulum appears without a restart")
    ok("notifications/tools/list_changed" in notes, "client was told the tool list changed")
    body, err, _ = call("run_pendulum", amplitude=30)
    ok(err and body["status"] == "refused", "new instrument is refused until its selftest")
    pend_refused = body
    body, err, _ = call("invntr_selftest", instrument="pendulum")
    ok(not err and body["admitted"], "pendulum passes its selftest")
    cli = subprocess.run([BIN, "admit", "pendulum", "--summary"], capture_output=True, text=True, env={**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": inst})
    brief = json.loads(cli.stdout)
    ok(cli.returncode == 0 and brief["admitted"] == 1 and brief["of"] == 1 and brief["known_answers_run"] >= 1 and brief["not_admitted"] == [] and "admitted 1 of 1" in brief["line"],
       "admit --summary prints the count and what was not admitted, not every case")
    pend, err, _ = call("run_pendulum", amplitude=60)
    ok(not err and abs(pend["values"]["ratio"] - 1.07318) < 1e-4, "pendulum at 60 degrees: T/T0 = 1.07318")
    # Issue #11, step 5: a script's source hash is its fingerprint, in a run and in a refusal.
    pend_rec, _, _ = call("invntr_show", run=pend["run"])
    pend_refused, _, _ = call("invntr_show", run=pend_refused["run"])
    ok(all(len(r.get("source_hash") or "") == 64 and r.get("source_hash") == r.get("instrument_hash") for r in (pend_rec, pend_refused)),
       f"a script's run record and its refusal both carry source_hash, equal to instrument_hash ({(pend_rec.get('source_hash') or '')[:12]})")

    # 5. Change the instrument: admission is revoked.
    with open(os.path.join(inst, "pendulum", "run.py"), "a") as fh:
        fh.write("\n# edited\n")
    body, err, _ = call("run_pendulum", amplitude=60)
    ok(err and "changed since" in body["error"], "editing an instrument revokes its admission")
    body, err, _ = call("invntr_replay", run=pend["run"])
    ok(err and body["status"] == "refused", "replay is refused too until the selftest passes again")

    # A broken manifest is reported, not fatal.
    os.makedirs(os.path.join(inst, "broken"))
    with open(os.path.join(inst, "broken", "instrument.json"), "w") as fh:
        fh.write("{not json")
    listing, err, _ = call("invntr_instruments")
    ok(any(b["folder"] == "broken" for b in listing["broken"]), "a broken instrument folder is listed with its error")

    # A selftest with no expectations must not admit anything.
    vac = os.path.join(inst, "vacuous")
    shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), vac)
    m = json.load(open(os.path.join(vac, "instrument.json")))
    m["name"], m["selftest"] = "vacuous", [{"name": "exits fine", "inputs": {}}]
    json.dump(m, open(os.path.join(vac, "instrument.json"), "w"))
    body, err, _ = call("invntr_selftest", instrument="vacuous")
    ok(err and "no \"expect\"" in str(body), "a selftest case without expectations is rejected")
    body, err, _ = call("run_vacuous")
    ok(err and body["status"] == "refused", "so that instrument stays refused")

    # A run past its timeout is killed, child processes included, and journalled as failed.
    slow = os.path.join(inst, "slow")
    os.makedirs(slow)
    marker = f"bench-e2e-sleeper-{os.getpid()}"
    json.dump({"name": "slow", "command": ["python3", "{dir}/run.py", marker], "timeout_s": 2,
               "inputs": {"type": "object", "properties": {}}, "selftest": [{"name": "t", "inputs": {}, "expect": {"done": {"equals": 1}}}]},
              open(os.path.join(slow, "instrument.json"), "w"))
    # A parent and a child both sleeping: the timeout must stop the whole process group.
    open(os.path.join(slow, "run.py"), "w").write("import subprocess, sys, time\nsubprocess.Popen([sys.executable, '-c', 'import time; time.sleep(120)', sys.argv[1]])\ntime.sleep(120)\n")
    body, err, _ = call("invntr_selftest", instrument="slow")
    ok(err and "timed out" in str(body["cases"][0].get("error")), "a run past timeout_s is stopped and reported")
    left = subprocess.run(["pgrep", "-f", marker], capture_output=True, text=True).stdout.split()
    ok(not left, "no process outlives the timeout")

    journal, _, _ = call("invntr_journal", last=100)
    old_name, err, _ = call("bench_journal", last=100)
    ok(not err and old_name == journal, "the old tool names (bench_journal) still work")
    ok(len(journal) >= 15 and all("status" in r for r in journal), "every call, failed ones included, is in the journal")
    ids = [r["run"] for r in journal]
    ok(len(ids) == len(set(ids)), "run ids are unique")

    body, _, imgs = call("invntr_file", run=plot["run"], file="plot.png")
    ok(imgs and imgs[0]["mimeType"] == "image/png", "invntr_file returns images")

    page, err, _ = call("invntr_view")
    html = open(page["page"]).read()
    ok(beam["run"] in html and "data:image/png;base64" in html, "the human page lists runs with images")

    # Studies: runs grouped under one question, kept beside the journal.
    st, err, _ = call("invntr_study", name="beam check", runs=[beam["run"], beam["run"]], note="does it hold")
    ok(not err and st["runs"] == [beam["run"]] and st["note"] == "does it hold", "invntr_study groups runs once each, with a note")
    body, err, _ = call("invntr_study", name="beam check", runs=["r9999"])
    ok(err and "no run called r9999" in str(body), "a study refuses a run the journal does not have")

    # 6b. A recipe: the study as a file another lab can run again.
    call("invntr_study", name="recipe check", runs=[plot["run"]], note="a beam and a plot of its deflection")
    rfile = os.path.join(os.path.dirname(lab), "beam-and-plot.json")
    saved, err, _ = call("invntr_recipe_save", study="recipe check", file=rfile)
    recipe = json.load(open(rfile))
    steps = recipe["steps"]
    ok(not err and saved["steps"] == 2 and [s_["id"] for s_ in steps] == ["beam", "plot"] and steps[1]["inputs"]["csv"] == "@beam/deflection.csv",
       "invntr_recipe_save writes the study's steps, pulls in the run the plot reads from, and keeps the reference between them by step")
    ok(steps[0]["readings"]["max_deflection"]["value"] == beam["values"]["max_deflection"] and recipe["instruments"]["beam"], "the recipe carries the readings this lab got and the instruments' versions")
    again, err, _ = call("invntr_recipe_run", file=rfile, study="recipe again")
    ok(not err and again["summary"] == {"steps": 2, "agree": 2, "differ": 0, "failed": 0, "skipped": 0} and again["steps"][1]["run"] != plot["run"],
       "invntr_recipe_run makes every step again as new journalled runs, and every reading agrees")
    recipe["steps"][0]["readings"]["max_deflection"]["value"] *= 1.001
    recipe["steps"].insert(1, {"id": "ghost", "instrument": "no_such_instrument", "inputs": {"x": "@beam:max_deflection"}})
    recipe["steps"].append({"id": "after_ghost", "instrument": "plot", "inputs": {"csv": "@beam/deflection.csv", "title": "@ghost:label"}})
    json.dump(recipe, open(rfile, "w"))
    off, err, _ = call("invntr_recipe_run", file=rfile, study="recipe off")
    by = {s_["id"]: s_ for s_ in off["steps"]}
    ok(err and by["beam"]["status"] == "differs" and by["beam"]["differences"][0]["reading"] == "max_deflection", "a reading that does not match the recipe is named, with both values")
    ok(by["ghost"]["status"] == "skipped" and "no instrument called" in by["ghost"]["why"] and by["after_ghost"]["status"] == "skipped" and "needs step ghost" in by["after_ghost"]["why"]
       and by["plot"]["status"] == "agrees", "a step this lab cannot run is skipped with the reason, and so is the step that needs it; the rest still run")
    # Two file inputs that bring files with the same name (two runs' deflection.csv) must not
    # overwrite each other: the plot's readings come from csv, the overlay is drawn beside it.
    heavy, err, _ = call("run_beam", support="cantilever", load="point_end", P=4000, length=1.5)
    ov, err2, _ = call("run_plot", csv=f"@{beam['run']}/deflection.csv", overlay_csv=f"@{heavy['run']}/deflection.csv")
    col = [k for k in ov["values"] if k.endswith("_max") and k != "points"]
    ok(not err and not err2 and col and abs(ov["values"][col[0]] - beam["values"]["max_deflection"]) <= 1e-9 * abs(beam["values"]["max_deflection"]) + 1e-12,
       "csv and overlay_csv with the same file name are staged side by side; the readings come from csv")

    # A recipe given by a relative path that climbs (`../papers/x.json`, as a reader runs it from a lab
    # beside a clone) finds the files beside it; a recipe that names a file outside its own folder does not.
    rdir = os.path.join(tmp, "papers"); os.makedirs(os.path.join(rdir, "imp.files"), exist_ok=True)
    open(os.path.join(rdir, "imp.files", "data.csv"), "w").write("x,y\n1,2\n")
    open(os.path.join(tmp, "outside.csv"), "w").write("x,y\n3,4\n")
    json.dump({"format": "invntr-recipe-1", "name": "imp", "instruments": {}, "steps": [{"id": "files", "import": {"files": ["data.csv"], "note": "n"}}]},
              open(os.path.join(rdir, "imp.json"), "w"))
    json.dump({"format": "invntr-recipe-1", "name": "evil", "instruments": {}, "steps": [{"id": "files", "import": {"files": ["../outside.csv"], "note": "n"}}]},
              open(os.path.join(rdir, "evil.json"), "w"))
    beside = os.path.join(tmp, "readerlab"); os.makedirs(beside, exist_ok=True)
    renv = {**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": inst}
    rel = json.loads(subprocess.run([os.path.abspath(BIN), "recipe", "run", "../papers/imp.json"], capture_output=True, text=True, env=renv, cwd=beside).stdout)
    evil = json.loads(subprocess.run([os.path.abspath(BIN), "recipe", "run", "../papers/evil.json"], capture_output=True, text=True, env=renv, cwd=beside).stdout)
    ok(rel["steps"][0]["status"] == "agrees" and evil["steps"][0]["status"] == "skipped" and "outside its folder" in evil["steps"][0]["why"],
       "a recipe run by a relative path with .. imports the files beside it; a recipe naming ../ for a file is refused")

    # 7. The design engine: sweeps, stale runs, reports.
    def pct(xs, p):  # numpy's default percentile (linear between order statistics)
        s = sorted(xs); h = (len(s) - 1) * p; lo = int(h); hi = min(lo + 1, len(s) - 1)
        return s[lo] + (h - lo) * (s[hi] - s[lo])

    def close(a, b, tol=1e-12):
        return abs(a - b) <= tol * max(1.0, abs(a), abs(b))

    sw, err, _ = call("invntr_sweep", instrument="beam", base={"support": "cantilever", "load": "point_end"},
                      grid={"P": [1000, 2000, 3000], "length": [1.0, 2.0]}, collect=["max_deflection", "max_moment"],
                      within=[{"path": "max_deflection", "max": 0.01}], jobs=3, study="beam sweep")
    v = sw["values"]
    ok(not err and sw["status"] == "ok" and v["members"] == 6 and v["completed"] == 6 and v["failed"] == 0, "a grid sweep runs every combination (3 x 2)")
    rec, _, _ = call("invntr_show", run=sw["run"])
    rows = sorted(rec["values"]["table"].values(), key=lambda r: r["n"])
    ok([(r["P"], r["length"]) for r in rows] == [(p, l) for p in (1000, 2000, 3000) for l in (1.0, 2.0)], "grid members run in order, first path outermost")
    ok(all(close(r["max_deflection"], r["P"] * r["length"] ** 3 / (3 * 200e9 * 8e-6), 1e-9) for r in rows), "every sweep member matches PL^3/3EI")
    d = [r["max_deflection"] for r in rows]
    st = v["stats"]["max_deflection"]
    mean = sum(d) / len(d); sd = (sum((x - mean) ** 2 for x in d) / (len(d) - 1)) ** 0.5
    ok(st["count"] == 6 and close(st["min"], min(d)) and close(st["max"], max(d)) and close(st["mean"], mean) and close(st["sd"], sd)
       and all(close(st[k], pct(d, p)) for k, p in (("p5", .05), ("p50", .5), ("p95", .95))), "sweep statistics: count, min, max, mean, sd (n-1), 5/50/95th percentiles")
    meets = sum(x <= 0.01 for x in d)
    ok(v["criterion"]["meeting"] == meets and close(v["criterion"]["fraction"], meets / 6), "the fraction meeting a criterion is counted from the members")
    members = rec["members"]
    ok(len(members) == 6 and len(set(members)) == 6, "the sweep record lists its members' run ids")
    m0, _, _ = call("invntr_show", run=members[0])
    ok(m0["kind"] == "run" and m0["sweep"] == sw["run"] and m0["status"] == "ok", "each member is an ordinary journalled run that names its sweep")
    sp = m0.get("sweep_plan") or {}
    ok(sp.get("members") == 6 and sp.get("collect") == v["collected"] and sp.get("study") == "beam sweep" and len(sp.get("within", [])) == 1,
       "each member carries the sweep's plan (members, collect, within, study), so a window can show n of N while it runs")
    stl = [s for s in json.load(open(os.path.join(lab, "studies.json")))["studies"] if s["name"] == "beam sweep"][0]
    ok(stl["runs"] == [sw["run"]] + members, "--study puts the sweep and its members in the study")
    body, _, _ = call("invntr_file", run=sw["run"], file="table.csv")
    ok(body["text"].splitlines()[0].startswith("n,run,status,P,length,max_deflection") and len(body["text"].splitlines()) == 7, "the sweep writes its table as table.csv")
    lines = open(os.path.join(lab, "journal.jsonl")).read().splitlines()
    ok(all(json.loads(l) for l in lines), "members finishing in parallel never break a journal line")

    sw2, err, _ = call("invntr_sweep", instrument="beam", grid={"elements": [1, 10]}, collect=["max_deflection"])
    ok(not err and sw2["values"]["completed"] == 1 and sw2["values"]["failed"] == 1 and sw2["values"]["failed_by_status"] == {"invalid": 1}
       and "at least 2" in sw2["values"]["errors"][0]["error"], "failed members are counted and their error kept, not dropped")

    rnd = dict(instrument="beam", random={"P": {"normal": [2000, 100]}, "length": {"uniform": [1.0, 2.0]}}, count=8, seed=7, collect=["max_deflection"])
    a, err, _ = call("invntr_sweep", jobs=4, **rnd)
    b, _, _ = call("invntr_sweep", jobs=1, **rnd)
    c, _, _ = call("invntr_sweep", jobs=2, **{**rnd, "seed": 8})
    draws = lambda s: [(r["P"], r["length"]) for r in sorted(call("invntr_show", run=s["run"])[0]["values"]["table"].values(), key=lambda r: r["n"])]
    da, db, dc = draws(a), draws(b), draws(c)
    ok(not err and len(da) == 8 and da == db, "the same seed gives the same draws, whatever the jobs count")
    ok(da != dc, "another seed gives other draws")
    ok(all(1.0 <= l <= 2.0 for _, l in da) and a["values"]["input_stats"]["length"]["count"] == 8, "uniform draws stay within their limits")

    cmp_base = {"reference": {"a": {"x": 100}, "b": {"x": 50}}, "measured": {"a": {"x": 100}, "b": {"x": 50}}}
    body, err, _ = call("invntr_selftest", instrument="compare")
    ok(not err, "compare passes its selftest")
    sw3, err, _ = call("invntr_sweep", instrument="compare", base=cmp_base, grid={"measured.a.x": [95, 100, 103]},
                       collect=["cells.*.error_pct", "max_abs_error_pct"])
    st = sw3["values"]["stats"]
    ok(not err and st["max_abs_error_pct"]["max"] == 5.0 and st["max_abs_error_pct"]["min"] == 0.0, "a dotted path reaches into a nested input (measured.a.x)")
    ok(st["cells.*.error_pct"]["count"] == 6 and close(st["cells.*.error_pct"]["min"], -5.0) and close(st["cells.*.error_pct"]["max"], 3.0), "a wildcard collects one path segment across keys")

    cmp, err, _ = call("run_compare", **cmp_base)
    k1, err1, _ = call("run_unitprobe", count=f"@{cmp['run']}:cells.a x.error_pct")
    k2, err2, _ = call("run_unitprobe", count=f"@{cmp['run']}:cells.a x.error_pct unchecked")
    ok(not err and not err1 and not err2 and k1["inputs"]["count"] == 0.0 and k1["units"][0]["status"] == "unchecked" and k2["units"][0]["status"] == "overridden",
       "a key with a space in it (compare's cells.a x) still resolves, with or without a modifier")
    # A list index (precompressions.0) and a wildcard over keys that differ per member: strip keys its
    # cases by the precompression's value (dl_0p9pct, dl_1p1pct).
    body, err, _ = call("invntr_selftest", instrument="strip")
    ok(not err, "strip passes its selftest")
    hv = {"config": "bidirectional", "alpha_deg": 6, "precompressions": [0.01], "length_m": 0.05, "thickness_m": 8e-5,
          "width_m": 0.01, "E_Pa": 185e9, "mass_kg": 0.0167}
    sw4, err, _ = call("invntr_sweep", instrument="strip", base=hv, grid={"precompressions.0": [0.009, 0.011]},
                       collect=["cases.*.natural_frequency_Hz"], jobs=2)
    r4, _, _ = call("invntr_show", run=sw4["run"])
    rows = sorted(r4["values"]["table"].values(), key=lambda r: r["n"])
    keys = [list(call("invntr_show", run=m)[0]["values"]["cases"]) for m in r4["members"]]
    mins = [call("invntr_show", run=m)[0]["inputs"]["precompressions"] for m in r4["members"]]
    ok(not err and mins == [[0.009], [0.011]], "a dotted path sets one item of a list input (precompressions.0)")
    f = [r["cases.*.natural_frequency_Hz"] for r in rows]
    ok(keys[0] != keys[1] and all(isinstance(x, float) for x in f) and f[1] > f[0] and sw4["values"]["stats"]["cases.*.natural_frequency_Hz"]["missing"] == 0,
       "a wildcard finds a reading under keys that differ member to member")

    n_before = len(open(os.path.join(lab, "journal.jsonl")).read().splitlines())
    body, err, _ = call("invntr_sweep", instrument="beam", grid={"P.0": [1, 2]})
    ok(err and body["status"] == "invalid" and "single value" in body["error"], "a path into a single value is refused before any member runs")
    body, err, _ = call("invntr_sweep", instrument="fatigue", grid={"x": [1]})
    n_after = len(open(os.path.join(lab, "journal.jsonl")).read().splitlines())
    ok(err and body["status"] == "refused" and n_after == n_before + 2, "an un-admitted instrument is one refused sweep record, not N refused runs")
    body, err, _ = call("invntr_replay", run=sw["run"])
    ok(err and "is a sweep" in str(body), "replaying a sweep says to replay its members")

    cli = subprocess.run([BIN, "sweep", "beam", "support=cantilever", "--grid=P=1000,2000", "--collect=max_deflection", "--jobs=2"],
                         capture_output=True, text=True, env={**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": inst})
    out = json.loads(cli.stdout)
    ok(cli.returncode == 0 and out["values"]["members"] == 2 and out["values"]["stats"]["max_deflection"]["count"] == 2, "bench sweep works on the command line too")

    # Stale runs. pend was made before pendulum's run.py was edited; a beam run fed by pend is stale through it.
    # (A ratio into a force: "unchecked" passes it, the reference keeps what was written.)
    fed, err, _ = call("run_beam", P=f"@{pend['run']}:ratio unchecked", length=1.5)
    frec, _, _ = call("invntr_show", run=fed["run"])
    ok(not err and frec["refs"] == [{"input": "P", "ref": f"@{pend['run']}:ratio unchecked", "run": pend["run"]}], "a run keeps the references it was written with")
    stale, err, _ = call("invntr_stale")
    s_ids = {s["run"]: s for s in stale["stale"]}
    ok(pend["run"] in s_ids and "changed since" in s_ids[pend["run"]]["reasons"][0], "a run made by an instrument that changed since is stale")
    ok(fed["run"] in s_ids and f"fed by {pend['run']}" in s_ids[fed["run"]]["reasons"][0], "a run fed (@run:key) by a stale run is stale")
    ok(beam["run"] not in s_ids and plot["run"] not in s_ids and sw["run"] not in s_ids, "runs of unchanged instruments are current")

    call("invntr_study", name="beam check", runs=[plot["run"], fed["run"]])
    rdir = os.path.join(tmp, "report")
    rep, err, _ = call("invntr_report", study="beam check", folder=rdir)
    text = open(os.path.join(rdir, "report.md")).read()
    ok(not err and "does it hold" in text and all(r in text for r in (beam["run"], plot["run"], fed["run"])), "the report states the question and cites every run")
    ok(f"![plot.png]({plot['run']}/plot.png)" in text and os.path.exists(os.path.join(rdir, plot["run"], "plot.png")), "the report shows its pictures, copied beside it")
    ok("Largest deflection" in text and "⚠ STALE" in text and rep["stale_runs"] == [fed["run"]], "the report uses the present block and marks the stale run")
    rep, err, _ = call("invntr_report", study="beam sweep", folder=os.path.join(tmp, "report2"))
    text = open(os.path.join(tmp, "report2", "report.md")).read()
    ok(not err and rep["runs"] == 1 and "| `max_deflection` | 6 |" in text and "Criterion" in text, "a sweep in a study shows its statistics, members folded under it")

    env = {**os.environ, "BENCH_LAB": lab, "BENCH_INSTRUMENTS": inst}
    cli = subprocess.run([BIN, "stale", fed["run"], beam["run"]], capture_output=True, text=True, env=env)
    out = json.loads(cli.stdout)
    ok(cli.returncode == 0 and out["checked"] == 2 and [s["run"] for s in out["stale"]] == [fed["run"]] and out["current"] == 1, "bench stale works on the command line, for chosen runs")
    body, err, _ = call("invntr_stale", runs=["r9999"])
    ok(err and "no run called r9999" in str(body), "bench stale refuses a run the journal does not have")
    cli = subprocess.run([BIN, "report", "beam check", os.path.join(tmp, "report3")], capture_output=True, text=True, env=env)
    ok(cli.returncode == 0 and json.loads(cli.stdout)["runs"] == 3 and os.path.exists(os.path.join(tmp, "report3", "report.md")), "bench report works on the command line")

    # bench publish: one self-contained page, every number with its receipt.
    import re

    def page_data(path):
        html = open(path, encoding="utf-8").read()
        m = re.search(r'<script type="application/json" id="bench-data">(.*?)</script>', html, re.S)
        return html, json.loads(m.group(1))

    def network_free(html):
        # Outside the data blocks, nothing may load from anywhere: no src/href to a URL, no
        # stylesheet link, @import, url(), fetch, XHR, sockets, dynamic import, beacons.
        code = re.sub(r'<script type="application/(json|octet-stream)"[^>]*>.*?</script>', "", html, flags=re.S)
        bad = [r'\bsrc\s*=\s*["\']?\s*(https?:)?//', r'<link\b', r'@import', r'url\(\s*["\']?\s*(https?:)?//', r'\bfetch\s*\(',
               r'XMLHttpRequest', r'WebSocket', r'\bimport\s*\(', r'EventSource', r'sendBeacon', r'<iframe\b']
        return [p for p in bad if re.search(p, code)], "Content-Security-Policy" in code and "default-src 'none'" in code

    ppath = os.path.join(tmp, "publish", "beam-check.html")
    pub, err, _ = call("invntr_publish", study="beam check", out=ppath, replay=True)
    html, pdata = page_data(ppath)
    ok(not err and os.path.getsize(ppath) == pub["bytes"] and pdata["format"] == "bench-publish 1", "invntr_publish writes one page whose embedded data parses")
    hits, csp = network_free(html)
    ok(not hits and csp, f"the page makes no network requests and forbids them in its CSP {hits}")
    stl = [s for s in json.load(open(os.path.join(lab, "studies.json")))["studies"] if s["name"] == "beam check"][0]
    ok(pdata["study"]["runs"] == stl["runs"] and all(r in pdata["runs"] for r in stl["runs"]), "every run of the study is on the page, in the study's order")
    up = lambda rid: [e["from"] for e in pdata["runs"][rid]["upstream"]]
    pe = [e for e in pdata["runs"][fed["run"]]["upstream"] if e["from"] == pend["run"]]
    ok(beam["run"] in up(plot["run"]) and pend["run"] in pdata["runs"] and pe and pe[0]["kind"] == "value" and pe[0]["unit"]["status"] == "overridden",
       "a number's receipt traces its run upstream: the plot to the beam's file, the fed run to the pendulum reading (passed unchecked, and says so)")
    recs = [call("invntr_show", run=r)[0] for r in stl["runs"]]
    tally = {}
    for r in recs:
        for x in r.get("units", []):
            tally[x["status"]] = tally.get(x["status"], 0) + 1
    ok(pdata["summary"]["units"] == tally and pub["units"] == tally, f"the page's unit-check counts are the records' ({tally})")
    tb = pdata["trust"][pdata["runs"][beam["run"]]["trust"]]
    beam_cases = len(json.load(open(os.path.join(inst, "beam", "instrument.json")))["selftest"])
    ok(tb["graded"] and len(tb["cases"]) == beam_cases and tb["passed"] == beam_cases and all(c["found"] for c in tb["cases"]),
       "the receipt grades the instrument's journalled selftests again: every known-answer case found and passed")
    rp = pub["replay"]
    oks = [r for r in recs if r["status"] == "ok" and r["kind"] == "run"]
    ok(rp["asked"] == len(oks) and rp["identical"] == len(oks) and pdata["summary"]["replay"]["identical"] == len(oks)
       and all(pdata["runs"][r["id"]]["replays"][-1]["identical"] for r in oks), "--replay replays the cited runs first, journalled, and the page shows them bit-identical")

    # The size budget: a study with several scenes (strip's sweep and its members).
    call("invntr_study", name="strip scenes", runs=[sw4["run"]] + r4["members"])
    full = os.path.join(tmp, "publish", "strip-full.html")
    pf, err, _ = call("invntr_publish", study="strip scenes", out=full)
    fhtml, fdata = page_data(full)
    tags = dict(re.findall(r'class="bench-scene" data-hash="([0-9a-f]+)"[^>]*>([^<]*)</script>', fhtml))
    ok(not err and pf["scenes"]["total"] >= 2 and pf["scenes"]["embedded"] == pf["scenes"]["total"] and len(tags) == pf["scenes"]["total"]
       and fdata["hero"] in r4["members"], "every scene fits by default; the hero is the last run with a scene")
    hero_hash = fdata["runs"][fdata["hero"]]["scene"]
    other = min((h for h in tags if h != hero_hash), key=lambda h: len(tags[h]))
    cap = (pf["bytes"] - len(tags[other]) // 2) / 1e6
    small = os.path.join(tmp, "publish", "strip-small.html")
    ps, err, _ = call("invntr_publish", study="strip scenes", out=small, max_mb=cap)
    shtml, sdata = page_data(small)
    ok(not err and ps["bytes"] <= cap * 1e6 and os.path.getsize(small) <= cap * 1e6 and ps["scenes"]["left_out"] and sdata["scenes"][hero_hash]["embedded"]
       and any(not s["embedded"] for s in sdata["scenes"].values()), f"--max-mb is respected ({ps['bytes']} bytes <= {cap} MB): scenes left out and named, the hero kept")
    cli = subprocess.run([BIN, "publish", "strip scenes", os.path.join(tmp, "publish", "tiny.html"), "--max-mb=0.01"], capture_output=True, text=True, env=env)
    out = json.loads(cli.stdout) if cli.returncode == 0 else {}
    ok(out and out["scenes"]["embedded"] == 1 and any("over the" in w for w in out["warnings"]), "bench publish on the command line; a budget too small for the hero keeps the hero and says so")

    # 10. Claims, and a blind review by a scripted reviewer that reaches the lab only through the
    # MCP config the kernel hands it (the budget is enforced there, not by the reviewer).
    import hashlib
    note_file = os.path.join(tmp, "designer-notes.txt")
    open(note_file, "w").write("why I chose 1.5 m: DESIGNER-FILE-TEXT\n")
    imp, err, _ = call("invntr_import", paths=[note_file], note="DESIGNER-SECRET-NOTE-42: the margin is thin")
    call("invntr_study", name="beam design", runs=[beam["run"], imp["run"]], note="Does a 1.5 m steel cantilever with 2.5 kN at its tip bend less than 10 mm?")
    cl = subprocess.run([BIN, "claim", "beam design", f"--run={beam['run']}", "--reading=max_deflection", "--at-most=10", "--unit=mm", "--text=The tip bends at most 10 mm."], capture_output=True, text=True, env=env)
    c1 = json.loads(cl.stdout)
    ok(cl.returncode == 0 and c1["status"] == "ok" and c1["values"]["holds"] is True and c1["values"]["unit_check"]["status"] == "converted" and close(c1["values"]["bound"]["max"], 0.01),
       "bench claim: --unit=mm on a reading in m is converted (10 mm = 0.01 m), and the claim holds on the record")
    c2, err2, _ = call("invntr_claim", study="beam design", run=beam["run"], reading="max_moment", at_least=5000, text="The root moment is at least 5 kN m.")
    ok(not err2 and c2["status"] == "ok" and c2["values"]["holds"] is False and c2["values"]["unit_check"]["status"] == "none", "invntr_claim: a claim the run does not meet is recorded as failing on the record")
    cl = subprocess.run([BIN, "claim", "beam design", f"--run={beam['run']}", "--reading=max_deflection", "--at-most=10", "--unit=N", "--text=wrong unit"], capture_output=True, text=True, env=env)
    c3 = json.loads(cl.stdout)
    ok(cl.returncode == 2 and c3["status"] == "invalid" and "a force" in c3["error"] and "a length" in c3["error"], "a claim whose --unit is of another kind (N against a length) is refused, journalled as invalid")
    c4, err4, _ = call("invntr_claim", study="beam design", run=beam["run"], reading="max_deflection", within="0.001:0.002", text="The tip bends between 1 and 2 mm.")
    ok(not err4 and c4["values"]["holds"] is True and c4["values"]["bound"] == {"min": 0.001, "max": 0.002}, "a claim --within is judged against both sides")
    lst, _, _ = call("invntr_claims", study="beam design")
    ok(lst["ok"] == 3 and lst["invalid"] == 1 and lst["holding"] == 2 and lst["failing"] == 1, "invntr_claims lists the study's claims and their state")
    studies = json.load(open(os.path.join(lab, "studies.json")))["studies"]
    ok(not any(c["run"] in s["runs"] for s in studies for c in (c1, c2, c3, c4)), "claims are journal records of their study, never listed among its runs")
    ok({"invntr_claim", "invntr_claims", "invntr_review"} <= tools(), "invntr_claim, invntr_claims and invntr_review are MCP tools")
    norev = subprocess.run([BIN, "review", "beam check"], capture_output=True, text=True, env=env)
    ok(norev.returncode != 0 and "no claims" in norev.stderr, "a study without claims is not reviewed")

    fake = os.path.join(tmp, "fake_reviewer.py")
    seen_path = os.path.join(tmp, "seen.json")
    open(fake, "w").write(r'''
import json, os, subprocess, sys
seen = {"stdin": sys.stdin.read(), "packet_text": open(os.environ["BENCH_REVIEW_PACKET"]).read()}
seen["env_bench"] = sorted(k for k in os.environ if k.startswith(("BENCH_", "INVNTR_")) and not k.startswith("BENCH_REVIEW_"))
cfg = json.load(open(os.environ["BENCH_REVIEW_MCP_CONFIG"]))["mcpServers"]["invntr"]
packet = json.loads(seen["packet_text"])
p = subprocess.Popen([cfg["command"]] + cfg["args"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, **cfg.get("env", {})})
n = [0]
def rpc(method, params=None):
    n[0] += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n[0], "method": method, "params": params or {}}) + "\n"); p.stdin.flush()
    while True:
        m = json.loads(p.stdout.readline())
        if m.get("id") == n[0]:
            return m
def call(tool, **args):
    m = rpc("tools/call", {"name": tool, "arguments": args})
    if "error" in m:
        return {"rpc_error": m["error"]["message"]}
    t = m["result"]["content"][0]["text"]
    try:
        body = json.loads(t)
    except Exception:
        body = {"text": t}
    if isinstance(body, dict):
        body["_is_error"] = m["result"]["isError"]
    return body
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fake-reviewer", "version": "0"}})
p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"); p.stdin.flush()
seen["tools"] = sorted(t["name"] for t in rpc("tools/list")["result"]["tools"])
cl = {c["text"]: c for c in packet["claims"]}
c1, c2, c4 = cl["The tip bends at most 10 mm."]["id"], cl["The root moment is at least 5 kN m."]["id"], cl["The tip bends between 1 and 2 mm."]["id"]
run0 = cl["The tip bends at most 10 mm."]["run"]
base = {"support": "cantilever", "load": "point_end", "length": 1.5}
seen["over"] = call("invntr_sweep", instrument="beam", base_run=run0, grid={"P": [1000, 2000, 3000, 4000, 5000]}, collect=["max_deflection"])
sw = seen["sweep"] = call("invntr_sweep", instrument="beam", base_run=run0, grid={"P": [2500, 5000, 7500]}, collect=["max_deflection", "max_moment"], within=[{"path": "max_deflection", "max": 0.01}])
r1 = seen["run"] = call("run_beam", P=5000, **base)
seen["n_plus_1"] = call("run_beam", P=6000, **base)
seen["ref_claim"] = call("run_beam", P="@" + c1 + ":value", length=1.5)
seen["plot"] = call("run_plot", csv="@" + run0 + "/deflection.csv")
seen["import"] = call("invntr_import", paths=[os.environ["BENCH_REVIEW_PACKET"]])
seen["log"] = call("invntr_file", run=run0, file="log")
imp = [r["id"] for r in packet["runs"] if r.get("kind") == "import"]
seen["show_import"] = call("invntr_show", run=imp[0])
seen["import_file"] = call("invntr_file", run=imp[0], file="designer-notes.txt")
seen["budget"] = call("invntr_budget")
json.dump(seen, open(sys.argv[1], "w"), indent=1)
p.stdin.close(); p.wait()
report = {"summary": "A scripted attack: heavier loads, one wrong number, one made-up run.",
  "claims": [
    {"claim": c1, "verdict": "survived", "summary": "Three times the load still bends it less than 10 mm.",
     "attacks": [{"hypothesis": "A heavier load bends the tip past 10 mm.", "runs": [sw["run"]],
                  "decides": {"run": sw["run"], "reading": "stats.max_deflection.max", "value": sw["values"]["stats"]["max_deflection"]["max"]}, "result": "At 7.5 kN the tip bends about 5.3 mm."}]},
    {"claim": c2, "verdict": "collapsed", "summary": "A deliberately wrong number.",
     "attacks": [{"hypothesis": "The moment is far higher.", "runs": [r1["run"]], "decides": {"run": r1["run"], "reading": "max_moment", "value": 12345.0}, "result": "wrong on purpose"}]},
    {"claim": c4, "verdict": "weakened", "summary": "Cites a run that does not exist.",
     "attacks": [{"hypothesis": "A made-up run.", "runs": ["r9999"], "decides": {"run": "r9999", "reading": "max_deflection", "value": 0.002}, "result": "no such run"}]},
    {"claim": "r8888", "verdict": "survived", "summary": "A claim the study does not have.", "attacks": []}],
  "concerns": [{"text": "The load may be dynamic, not static.", "runs": [sw["run"]]}, {"text": "The steel's modulus is assumed, not measured.", "untested": True}]}
print("I attacked the claims.\n```json\n" + json.dumps(report, indent=1) + "\n```")
''')
    rv = subprocess.run([BIN, "review", "beam design", f"--reviewer={sys.executable} {fake} {seen_path}", "--max-runs=4", "--max-minutes=5"],
                        capture_output=True, text=True, env=env, timeout=900)
    R = json.loads(rv.stdout) if rv.stdout.strip().startswith("{") else {}
    seen = json.load(open(seen_path)) if os.path.exists(seen_path) else {}
    ok(rv.returncode == 0 and R.get("status") == "ok" and seen, f"bench review runs the scripted reviewer and stores its review {rv.stderr[-400:] if rv.returncode else ''}")
    banned = {"invntr_import", "invntr_publish", "invntr_report", "invntr_view", "invntr_study", "invntr_selftest", "invntr_claim", "invntr_review", "run_plot", "run_unitprobe"}
    ok({"run_beam", "invntr_sweep", "invntr_show", "invntr_budget"} <= set(seen["tools"]) and not banned & set(seen["tools"]),
       "the reviewer's MCP server lists only read tools, sweeps, replays, the study's instruments and its budget")
    ok(seen["env_bench"] == [], "the reviewer's environment carries no BENCH_* variable but its own files")
    pk = json.loads(seen["packet_text"])
    logs = {json.loads(l).get("log") for l in open(os.path.join(lab, "journal.jsonl"))} - {None}
    ok(pk["study"]["requirement"].startswith("Does a 1.5 m") and len(pk["claims"]) == 3 and any(r["id"] == beam["run"] for r in pk["runs"])
       and seen["packet_text"] in seen["stdin"], "the packet carries the requirement, the claims and the runs as facts, and the prompt carries the packet")
    ok("DESIGNER-SECRET-NOTE" not in seen["packet_text"] and "DESIGNER-FILE-TEXT" not in seen["packet_text"] and '"log"' not in seen["packet_text"]
       and not any(h in seen["packet_text"] for h in logs), "the packet carries no notes and no logs (no import note, no notes file, no log hash)")
    ok(seen["over"]["_is_error"] and seen["over"]["status"] == "refused" and "5 members" in seen["over"]["error"] and "budget of 4 runs" in seen["over"]["error"],
       "the budget refuses a sweep one member over it before any member runs")
    ok(seen["sweep"]["status"] == "ok" and seen["sweep"]["values"]["members"] == 3 and seen["run"]["status"] == "ok", "a sweep of 3 and one run fit a budget of 4 exactly")
    ok(seen["n_plus_1"]["status"] == "refused" and "budget of 4 runs" in seen["n_plus_1"]["error"] and seen["budget"]["runs_used"] == 4 and seen["budget"]["runs_left"] == 0,
       "run N+1 is refused, with the reason; bench_budget says 4 of 4 used")
    said = lambda b: b.get("error") or b.get("text") or b.get("rpc_error") or ""
    ok(seen["plot"]["status"] == "refused" and "not one of the instruments" in seen["plot"]["error"] and seen["import"]["_is_error"] and "not available to a blind reviewer" in said(seen["import"])
       and "logs are not part of a blind review" in said(seen["log"]) and "hidden" in seen["show_import"]["inputs"]["note"] and "not part of a blind review" in said(seen["import_file"]),
       "the reviewer cannot use another instrument, import files, read logs, an import's note or its files")
    studies = json.load(open(os.path.join(lab, "studies.json")))["studies"]
    rst = [s for s in studies if s["name"] == R["review_study"]]
    jr = {json.loads(l)["id"]: json.loads(l) for l in open(os.path.join(lab, "journal.jsonl"))}
    ok(R["review_study"].startswith("Review of beam design (") and rst and seen["sweep"]["run"] in rst[0]["runs"] and seen["run"]["run"] in rst[0]["runs"]
       and len(rst[0]["runs"]) == 1 + 3 + 1 + 4 and sum(jr[i]["status"] == "refused" for i in rst[0]["runs"]) == 4,
       "the review study holds the sweep, its members, the run and the four refused calls, each journalled")
    ok(seen["ref_claim"]["status"] == "refused" and "claim record" in seen["ref_claim"]["error"], "a reference to a record that is not a run (a claim) is refused")
    by = {c["claim"]: c for c in R["claims"]}
    a1 = by[c1["run"]]["attacks"][0]
    ok(by[c1["run"]]["label"] == "survived" and a1["checked"] == "supported", "a verdict backed by a sweep statistic (stats.max_deflection.max) is supported")
    ok(by[c2["run"]]["label"] == "unsupported" and any("12345" in p and "7500" in p for p in by[c2["run"]]["attacks"][0]["problems"]),
       "a number the journal does not hold (12345 for 7500) is marked unsupported, with the journal's value")
    ok(by[c4["run"]]["label"] == "unsupported" and any("r9999 is not in the lab" in p for p in by[c4["run"]]["attacks"][0]["problems"]), "a run id the lab does not have is marked unsupported")
    ok([u["claim"] for u in R["unknown_claims"]] == ["r8888"] and [c["checked"] for c in R["concerns"]] == ["supported", "untested"], "an invented claim id is flagged; concerns are backed or untested")
    ok(R["counts"] == {"survived": 1, "weakened": 0, "collapsed": 0, "not_tested": 0, "unsupported": 2} and R["budget"]["runs_used"] == 4 and R["budget"]["refused_calls"] == 4,
       f"the checked report's counts and the budget used ({R['counts']})")
    rec, _, _ = call("invntr_show", run=R["review"])
    ok(rec["kind"] == "review" and rec["study"] == "beam design" and rec["packet_hash"] == hashlib.sha256(seen["packet_text"].encode()).hexdigest()
       and {"packet.json", "prompt.txt", "stdout.txt", "report.json"} <= set(rec["files"]) and rec["values"]["report"]["claims"][1]["attacks"][0]["decides"]["value"] == 12345.0
       and "fake_reviewer.py" in " ".join(rec["inputs"]["command"]) and rec["values"]["checked"]["claims"][0]["attacks"][0]["bound_here"] == "holds",
       "the review record keeps the packet's hash, the command, the raw report and the checked one")
    lst, _, _ = call("invntr_claims", study="beam design")
    ok([c.get("review", {}).get("verdict") for c in lst["claims"] if c["status"] == "ok"] == ["survived", "collapsed", "weakened"], "invntr_claims shows the latest review's verdict per claim")
    apath = os.path.join(tmp, "publish", "beam-design.html")
    pa, err, _ = call("invntr_publish", study="beam design", out=apath)
    ahtml, adata = page_data(apath)
    hits, csp = network_free(ahtml)
    rvw = adata["reviews"][-1]
    ok(not err and rvw["counts"] == R["counts"] and rvw["headline"].startswith("An independent reviewer") and "1 of 3 claims survived" in rvw["headline"]
       and len(adata["claims"]) == 4 and "Attack Report" in ahtml and not hits and csp, "bench publish carries the Attack Report: headline, verdict counts, the four claims")
    ok(all(i in adata["runs"] for i in rst[0]["runs"]) and "stdout" not in json.dumps(rvw), "the reviewer's runs are on the page as receipts; its raw output is not")

    # A second reviewer sees none of the first one's runs, and a review that makes no run of its own
    # (verdicts that only quote the designer's numbers back) does not pass.
    lazy = os.path.join(tmp, "lazy_reviewer.py")
    seen2_path = os.path.join(tmp, "seen2.json")
    open(lazy, "w").write(r'''
import json, os, subprocess, sys
cfg = json.load(open(os.environ["BENCH_REVIEW_MCP_CONFIG"]))["mcpServers"]["invntr"]
pk = json.load(open(os.environ["BENCH_REVIEW_PACKET"]))
p = subprocess.Popen([cfg["command"]] + cfg["args"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, **cfg.get("env", {})})
def rpc(i, method, params):
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n"); p.stdin.flush()
    while True:
        m = json.loads(p.stdout.readline())
        if m.get("id") == i:
            return m["result"]
rpc(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "lazy", "version": "0"}})
j = rpc(2, "tools/call", {"name": "invntr_journal", "arguments": {"last": 100000}})
sh = rpc(3, "tools/call", {"name": "invntr_show", "arguments": {"run": sys.argv[2]}})
json.dump({"journal": [r["run"] for r in json.loads(j["content"][0]["text"])], "show": sh["content"][0]["text"], "show_error": sh["isError"]}, open(sys.argv[1], "w"))
p.stdin.close(); p.wait()
print(json.dumps({"claims": [{"claim": c["id"], "verdict": "survived", "attacks": [{"hypothesis": "h", "runs": [c["run"]],
    "decides": {"run": c["run"], "reading": c["reading"], "value": c["value_on_record"]}}]} for c in pk["claims"]]}))
''')
    rv2 = subprocess.run([BIN, "review", "beam design", f"--reviewer={sys.executable} {lazy} {seen2_path} {seen['sweep']['run']}", "--max-runs=4"],
                         capture_output=True, text=True, env=env, timeout=600)
    R2 = json.loads(rv2.stdout) if rv2.stdout.strip().startswith("{") else {}
    seen2 = json.load(open(seen2_path))
    ok(not set(rst[0]["runs"]) & set(seen2["journal"]) and seen2["show_error"] and "another review" in seen2["show"],
       "a second reviewer cannot list or open the first review's runs")
    ok(rv2.returncode == 2 and R2.get("status") == "failed" and "made no run of its own" in R2.get("error", ""),
       "a review that made no run of its own fails, even when every number it quotes is right")

    # 11. Calibration: chosen inputs of an instrument fitted to a "measurement" whose answer is
    # known, every trial a journalled run, the budget enforced, a held-out comparison reported but
    # never fitted, and the page's Calibration section.
    import math as _m
    cp = os.path.join(inst, "calprobe")
    os.makedirs(cp)
    json.dump({"name": "calprobe", "version": "0", "command": ["python3", "{dir}/run.py"],
               "inputs": {"type": "object", "properties": {"f_n_Hz": {"type": "number", "default": 10}, "zeta": {"type": "number", "default": 0.05},
                          "f_lo_Hz": {"type": "number", "default": 5}, "f_hi_Hz": {"type": "number", "default": 20}, "n": {"type": "integer", "default": 61}}},
               "outputs": {"peak_Hz": {"unit": "Hz"}, "amp_first": {"unit": "mm"}},
               "selftest": [{"name": "static: 1000 / (2 pi f_n)^2 mm per m/s^2", "inputs": {"f_n_Hz": 10, "f_lo_Hz": 0.001, "f_hi_Hz": 0.001, "n": 1},
                             "expect": {"amp_first": {"value": 1000 / (2 * _m.pi * 10) ** 2, "rel_tol": 1e-6}}}]},
              open(os.path.join(cp, "instrument.json"), "w"))
    open(os.path.join(cp, "run.py"), "w").write(
        "import json, math\nr = json.load(open('request.json'))['inputs']\nwn = 2 * math.pi * r['f_n_Hz']\nn = r['n']\nrows = []\n"
        "for k in range(n):\n    f = r['f_lo_Hz'] + (r['f_hi_Hz'] - r['f_lo_Hz']) * (k / (n - 1) if n > 1 else 0)\n    w = 2 * math.pi * f\n"
        "    rows.append((f, 1000 / abs(complex(wn * wn - w * w, 2 * r['zeta'] * wn * w))))\n"
        "open('out/curve.csv', 'w').write('frequency_Hz,amp_mm\\n' + ''.join(f'{f!r},{a!r}\\n' for f, a in rows))\n"
        "pk = max(rows, key=lambda x: x[1])\njson.dump({'values': {'amp_first': rows[0][1], 'peak_Hz': pk[0]}}, open('result.json', 'w'))\n")
    body, err, _ = call("invntr_selftest", instrument="calprobe")
    ok(not err and body["admitted"], "the calibration probe passes its selftest")

    def frf_csv(path, fn, z, gain, f0, f1, n):
        wn = 2 * _m.pi * fn
        with open(path, "w") as fh:
            fh.write("frequency_Hz,amp_mm\n")
            for k in range(n):
                f = f0 + (f1 - f0) * k / (n - 1)
                w = 2 * _m.pi * f
                fh.write(f"{f!r},{gain * 1000 / abs(complex(wn * wn - w * w, 2 * z * wn * w))!r}\n")
    frf_csv(os.path.join(tmp, "measured.csv"), 13.0, 0.02, 1.25, 9.0, 17.0, 81)
    frf_csv(os.path.join(tmp, "heldout.csv"), 13.5, 0.02, 1.25, 9.0, 17.0, 41)
    meas, _, _ = call("invntr_import", paths=[os.path.join(tmp, "measured.csv"), os.path.join(tmp, "heldout.csv")], note="synthetic: f_n 13 Hz, zeta 0.02, sensor 1.25; held out: f_n 13.5 Hz")
    cal_spec = {"instrument": "calprobe", "base": {"f_n_Hz": 11.0, "zeta": 0.05, "f_lo_Hz": 8, "f_hi_Hz": 18, "n": 101},
                "parameters": {"f_n_Hz": {"min": 8, "max": 20, "log": True}, "zeta": {"min": 0.005, "max": 0.2, "log": True},
                               "sensor": {"scale": True, "min": 0.5, "max": 2.0, "comparisons": ["frf", "held out"]}},
                "compare": [{"name": "frf", "model": {"file": "curve.csv", "x": "frequency_Hz", "y": "amp_mm"},
                             "measured": {"file": f"@{meas['run']}/measured.csv", "x": "frequency_Hz", "y": "amp_mm"}, "metric": "rms_log"}],
                "validate": [{"name": "held out", "model": {"file": "curve.csv", "x": "frequency_Hz", "y": "amp_mm"},
                              "measured": {"file": f"@{meas['run']}/heldout.csv", "x": "frequency_Hz", "y": "amp_mm"}, "metric": "rms_log"},
                             {"name": "peak", "model": {"reading": "peak_Hz"}, "measured": {"value": 13.0}, "metric": "rms_rel"}],
                "max_runs": 120, "jobs": 4, "profile": ["zeta"], "profile_iterations": 12, "study": "probe calibration"}
    n0 = len(open(os.path.join(lab, "journal.jsonl")).read().splitlines())
    open(os.path.join(tmp, "cal.json"), "w").write(json.dumps({**cal_spec, "max_runs": 4}))
    cli = subprocess.run([BIN, "calibrate", os.path.join(tmp, "cal.json")], capture_output=True, text=True, env=env)
    small = json.loads(cli.stdout) if cli.stdout.strip().startswith("{") else {}
    ok(cli.returncode == 2 and small.get("status") == "invalid" and "cannot cover the minimum" in small.get("error", "")
       and len(open(os.path.join(lab, "journal.jsonl")).read().splitlines()) == n0 + 1,
       "bench calibrate: a max_runs that cannot cover the base, first simplex and validation is refused before any run, journalled")
    body, err, _ = call("invntr_calibrate", **{**cal_spec, "max_runs": 6000})
    ok(err and body["status"] == "invalid" and "5000" in body["error"], "max_runs above the kernel's cap is refused")
    n1 = len(open(os.path.join(lab, "journal.jsonl")).read().splitlines())
    body, err, _ = call("invntr_calibrate", **{**cal_spec, "max_runs": 30, "starts": 40, "seed": 3})
    ok(err and body["status"] == "invalid" and "starts" in body["error"] and len(open(os.path.join(lab, "journal.jsonl")).read().splitlines()) == n1 + 1,
       "seeded random starts count against the minimum: too many for max_runs is refused before any run")
    cal, err, _ = call("invntr_calibrate", **cal_spec)
    cv = cal.get("values", {})
    fit = cv.get("fitted", {})
    ok(not err and cal["status"] == "ok" and abs(fit["f_n_Hz"] / 13.0 - 1) < 2e-3 and abs(fit["zeta"] / 0.02 - 1) < 2e-2 and abs(fit["sensor"] / 1.25 - 1) < 1e-2,
       f"invntr_calibrate recovers the known answer (f_n {fit.get('f_n_Hz')}, zeta {fit.get('zeta')}, sensor {fit.get('sensor')})")
    crec, _, _ = call("invntr_show", run=cal["run"])
    mem = crec["members"]
    mrecs = [r for r in map(json.loads, open(os.path.join(lab, "journal.jsonl"))) if r.get("calibration") == cal["run"]]
    ok(len(mem) == len(mrecs) == crec["values"]["runs_used"] <= 120 and all(r["kind"] == "run" and r["instrument"] == "calprobe" and r["calibration_plan"]["role"] and "trial" in r["calibration_plan"]
                                                                          and r["calibration_plan"]["max_runs"] == 120 for r in mrecs),
       f"every trial is an ordinary journalled run naming its calibration and its plan ({len(mem)} runs, within max_runs)")
    P = crec["values"]["parameters"]
    ok(all(P[k]["band"][0] <= P[k]["value"] <= P[k]["band"][1] for k in P) and P["zeta"]["band_from"] == "profile" and P["f_n_Hz"]["band_from"] == "slice"
       and crec["values"]["misfit"]["before"] > 100 * crec["values"]["misfit"]["after"] and set(crec["files"]) == {"predicted_vs_measured.csv", "trials.csv", "plot.svg"},
       "the record: fitted values inside their bands (zeta by profile, f_n by slice), misfit before and after, the table, trials and plot")
    V = crec["values"]["validation"]
    ok(V["held out"]["fitted"] is False and V["held out"]["after"] > 0.05 and abs(fit["f_n_Hz"] - 13.0) < abs(fit["f_n_Hz"] - 13.5) / 10
       and V["peak"]["after"] < V["peak"]["before"] and crec["values"]["curves"]["held out"]["role"] == "validate",
       "validation comparisons are reported before and after, never fitted: the held-out curve (13.5 Hz) disagrees and the fit stays at 13 Hz")
    tab = call("invntr_file", run=cal["run"], file="predicted_vs_measured.csv")[0]["text"].splitlines()
    ok(tab[0] == "comparison,role,x,measured,before,after" and any(l.startswith("held out,validate,") for l in tab) and any(l.startswith("frf,fit,") for l in tab),
       "predicted_vs_measured.csv holds both roles, row by row")
    ch, err, _ = call("run_calprobe", f_n_Hz=f"@{cal['run']}:fitted.f_n_Hz")
    ok(not err and abs(ch["inputs"]["f_n_Hz"] - fit["f_n_Hz"]) < 1e-12, "a fitted value feeds another run by reference (@run:fitted.f_n_Hz)")
    cpath = os.path.join(tmp, "publish", "calibration.html")
    pc, err, _ = call("invntr_publish", study="probe calibration", out=cpath)
    chtml, cdata = page_data(cpath)
    hits, csp = network_free(chtml)
    best = crec["values"]["best_runs"]["frf"]
    ok(not err and cal["run"] in cdata["runs"] and best in cdata["runs"] and cdata["runs"][best]["in_study"] and cal["run"] in cdata["study"]["top"]
       and best not in cdata["study"]["top"] and (cdata.get("calibrations") or [None])[0] == cal["run"] and "bench-calibration" in chtml and not hits and csp,
       "bench publish shows the Calibration section: the record, its best run as a receipt, the trials folded under it")

    with open(os.path.join(inst, "beam", "run.py"), "a") as fh:
        fh.write("\n# edited\n")
    stale, _, _ = call("invntr_stale")
    s_ids = {s["run"]: s for s in stale["stale"]}
    ok(beam["run"] in s_ids and plot["run"] in s_ids and f"fed by {beam['run']}" in " ".join(s_ids[plot["run"]]["reasons"]), "editing beam makes its runs stale, and the plot fed by its file")
    ok(sw["run"] in s_ids and "6 of its 6 members" in s_ids[sw["run"]]["reasons"][0], "a sweep is stale when its members are")

    # 9. Process sandbox (macOS Seatbelt; Linux bubblewrap or Landlock): instruments cannot write outside
    # scratch, read lab internals or the home folder, or use the network.
    sandbox_off = (os.environ.get("INVNTR_SANDBOX") or os.environ.get("BENCH_SANDBOX") or "").lower() in ("0", "false", "off", "none")
    if sys.platform in ("darwin", "linux") and not sandbox_off:
        # A file in the real home folder, as a stand-in for keys and credentials kept there.
        home_secret = os.path.join(os.path.expanduser("~"), f".invntr-e2e-secret-{os.getpid()}")
        open(home_secret, "w").write("secret")
        sbx = os.path.join(inst, "sbxprobe")
        os.makedirs(sbx)
        escape_target = os.path.join(tmp, "escape.txt")
        json.dump({
            "name": "sbxprobe", "version": "0", "command": ["python3", "{dir}/run.py"],
            "inputs": {"type": "object", "properties": {"outside": {"type": "string", "default": escape_target}, "home_secret": {"type": "string", "default": home_secret}}},
            "selftest": [{"name": "blocked", "inputs": {"outside": escape_target, "home_secret": home_secret}, "expect": {
                "read_home_blocked": {"equals": True},
                "write_outside_blocked": {"equals": True},
                "write_inst_blocked": {"equals": True},
                "read_journal_blocked": {"equals": True},
                "network_blocked": {"equals": True},
                "scratch_write_ok": {"equals": True},
            }}],
        }, open(os.path.join(sbx, "instrument.json"), "w"))
        open(os.path.join(sbx, "run.py"), "w").write(
            "import json, os, socket\n"
            "req = json.load(open('request.json'))['inputs']\n"
            "def blocked(fn):\n"
            "    try:\n"
            "        fn()\n"
            "        return False\n"
            "    except (PermissionError, OSError):\n"
            "        return True\n"
            "w_out = blocked(lambda: open(req['outside'], 'w').write('escaped'))\n"
            "w_inst = blocked(lambda: open(os.path.join(os.environ['BENCH_INSTRUMENT_DIR'], 'pwned.txt'), 'w').write('x'))\n"
            "r_j = blocked(lambda: open(os.path.normpath(os.path.join(os.getcwd(), '..', '..', 'journal.jsonl'))).read())\n"
            "def try_net():\n"
            "    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)\n"
            "    s.settimeout(1.0)\n"
            "    try:\n"
            "        s.connect(('1.1.1.1', 80))\n"
            "    finally:\n"
            "        s.close()\n"
            "net = blocked(try_net)\n"
            "r_home = blocked(lambda: open(req['home_secret']).read())\n"
            "open('out/proof.txt', 'w').write('ok')\n"
            "json.dump({'values': {\n"
            "    'write_outside_blocked': w_out, 'write_inst_blocked': w_inst,\n"
            "    'read_journal_blocked': r_j, 'network_blocked': net, 'read_home_blocked': r_home,\n"
            "    'scratch_write_ok': os.path.exists('out/proof.txt'),\n"
            "}}, open('result.json', 'w'))\n"
        )
        try:
            body, err, _ = call("invntr_selftest", instrument="sbxprobe")
            if err or not body.get("admitted"):
                print(json.dumps(body, indent=1)[:2000])
            ok(not err and body["admitted"], "sandbox blocks writes outside scratch, writes to the instrument folder, reading the journal or the home folder, and network")
            sbx_run, err, _ = call("run_sbxprobe", outside=escape_target, home_secret=home_secret)
            sbx_rec, _, _ = call("invntr_show", run=sbx_run["run"])
            want = ("macos-seatbelt",) if sys.platform == "darwin" else ("linux-bwrap", "linux-landlock")
            ok(not err and not os.path.exists(escape_target) and sbx_rec.get("sandbox") in want,
               f"sandboxed run leaves outside path untouched and records sandbox={sbx_rec.get('sandbox')} in the journal")
        finally:
            os.remove(home_secret)

    # 12. A stale client (issue #7): a second server with --max-inline-tools=20 and exactly 20
    # admitted instruments. Its client lists the tools once, keeps that list, and ignores
    # tools/list_changed. k<n> gives y = n x. Every run writes out/ran.txt holding the time in ns, so
    # every run that really happens adds a new object to the lab's store: the "did it run" probe.
    s_lab, s_inst = os.path.join(tmp, "stale", "lab"), os.path.join(tmp, "stale", "instruments")
    s_env = {**os.environ, "INVNTR_LAB": s_lab, "INVNTR_INSTRUMENTS": s_inst}

    def lin(name, k, inp="x", version="1"):
        d = os.path.join(s_inst, name)
        os.makedirs(d, exist_ok=True)
        json.dump({"name": name, "version": version, "summary": f"y = {k} {inp}", "command": ["python3", "{dir}/run.py"],
                   "inputs": {"type": "object", "properties": {inp: {"type": "number", "default": 1}}},
                   "selftest": [{"name": f"y = {k} * 2", "inputs": {inp: 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]},
                  open(os.path.join(d, "instrument.json"), "w"))
        open(os.path.join(d, "run.py"), "w").write(
            "import json, time\nr = json.load(open('request.json'))['inputs']\nopen('out/ran.txt', 'w').write(str(time.time_ns()))\n"
            f"json.dump({{'values': {{'y': {k} * r['{inp}']}}}}, open('result.json', 'w'))\n")

    def s_admit(which):
        cli = subprocess.run([BIN, "admit", which, "--summary"], capture_output=True, text=True, env=s_env)
        return json.loads(cli.stdout)["admitted"] if cli.returncode == 0 else -1

    objects = lambda: len(os.listdir(os.path.join(s_lab, "objects")))
    jlines = lambda: open(os.path.join(s_lab, "journal.jsonl")).read().splitlines()
    ran = lambda recs: any(k in r for r in recs for k in ("values", "files", "log", "duration_s", "output_hash"))

    for k in range(1, 21):
        lin(f"k{k:02d}", k, inp="t" if k == 20 else "x")  # k20 takes t, so another instrument's inputs exist
    ok(s_admit("--all") == 20, "stale client: 20 small instruments are admitted (invntr admit --all)")
    sc = Client(["--max-inline-tools=20"], s_env)
    cached = sc.tools()
    ok(sorted(n for n in cached if n.startswith("run_")) == [f"run_k{k:02d}" for k in range(1, 21)]
       and {"invntr_run", "invntr_registry_search", "invntr_instruments"} <= set(cached) and sc.notes == [],
       "at 20 instruments and --max-inline-tools=20 the client caches all 20 run_<name> tools and the meta-tools; no notification yet")
    lin("k21", 21)
    ok(s_admit("k21") == 1, "a 21st instrument is added and admitted while the server runs")
    o0 = objects()
    r, err = sc.call("run_k05", x=3)
    ok(not err and r["status"] == "ok" and r["values"]["y"] == 15 and "ran.txt" in r["files"] and objects() > o0,
       "(a) a run_<name> from the cached list still dispatches above the cap: run_k05(x=3) = 15, its marker in the store")
    ok("notifications/tools/list_changed" in sc.notes, "the server sent tools/list_changed; this client ignores it and never lists again")
    listing, err = sc.call("invntr_instruments")
    k21 = [i for i in listing["instruments"] if i["name"] == "k21"]
    ok(not err and k21 and k21[0]["admission"] == "admitted", "the never-listed k21 is found, admitted, through invntr_instruments without re-listing")
    r, err = sc.call("invntr_run", instrument="k21", inputs={"x": 3})
    ok(not err and r["status"] == "ok" and r["values"]["y"] == 63 and "run_k21" not in cached, "(b) the never-listed k21 runs through invntr_run: k21(x=3) = 63")
    fresh = Client(["--max-inline-tools=20"], s_env)
    now = fresh.tools()
    fresh.close()
    ok(not any(n.startswith("run_") for n in now) and now == [n for n in cached if not n.startswith("run_")],
       "(c) a fresh tools/list above the cap (21 > 20) has no run_<name> tool and the same meta-tools, invntr_run and invntr_registry_search among them")

    # 13. Revoked: k07's file changes after the client cached its list.
    r, err = sc.call("run_k07", x=1)
    ok(not err and r["values"]["y"] == 7, "k07 runs before its file changes")
    with open(os.path.join(s_inst, "k07", "run.py"), "a") as fh:
        fh.write("\n# edited after the client cached its list\n")
    o0, j0 = objects(), len(jlines())
    a, err_a = sc.call("run_k07", x=1)
    b, err_b = sc.call("invntr_run", instrument="k07", inputs={"x": 1})
    ok(all(e and x["status"] == "refused" and "changed since" in x["error"] and "invntr_selftest" in x["hint"] for x, e in ((a, err_a), (b, err_b))),
       "the edited k07 is refused through its cached run_k07 and through invntr_run, and the refusal says to run invntr_selftest")
    ok(objects() == o0 and len(jlines()) == j0 + 2 and not ran(map(json.loads, jlines()[-2:])),
       "and its program did not run: no new object in the store, two refused records, neither with values, files or a log")

    # 14. Wrong and unknown tools through the meta-tool, on the client that never refreshed.
    o0, j0, i0 = objects(), len(jlines()), len(os.listdir(os.path.join(s_lab, "ids")))
    body, err = sc.call("invntr_run", instrument="k99", inputs={"x": 1})
    ok(err and "no instrument called k99" in body["error"] and body.get("next_tool") == "invntr_registry_install"
       and len(jlines()) == j0 and len(os.listdir(os.path.join(s_lab, "ids"))) == i0,
       "invntr_run with a name the lab does not have: the error names it, next_tool is invntr_registry_install, nothing journalled")
    lin("k22", 22)
    body, err = sc.call("invntr_run", instrument="k22", inputs={"x": 1})
    ok(err and body["status"] == "refused" and "not passed its selftest" in body["error"] and "invntr_selftest" in body["hint"],
       "invntr_run with an instrument installed but never admitted is refused, naming invntr_selftest")
    body, err = sc.call("invntr_run", instrument="k05", inputs={"t": 2})
    ok(err and body["status"] == "invalid" and "unknown input 't'" in body["error"] and "allowed: x" in body["error"] and "invntr_instruments" in body["hint"],
       "inputs that belong to another instrument (k20's t, sent to k05) are refused, naming the input, what is allowed and invntr_instruments")
    body, err = sc.call("run_k05", inputs={"x": 2})
    ok(err and body["status"] == "invalid" and "unknown input 'inputs'" in body["error"], "the meta-tool's shape sent to the cached run_k05 is refused, not run on defaults")
    body, err = sc.call("invntr_run", instrument="k05", x=5)
    ok(err and "inside \"inputs\"" in body["error"] and "nothing ran" in body["error"] and body.get("next_tool") == "invntr_instruments",
       "a cached tool's shape sent to invntr_run (x beside instrument) is refused, saying where the inputs go, not run on the default x")
    ok(objects() == o0 and len(jlines()) == j0 + 3 and not ran(map(json.loads, jlines()[-3:])),
       "none of those five calls ran a program: no new object; the three that reached an instrument are records without outputs")

    # 15. Decided at call time by the lab, not by the client's memory: k04 becomes version 2 with its
    # input renamed (x to u) and is admitted again; the client still remembers version 1 and x.
    lin("k04", 4, inp="u", version="2")
    ok(s_admit("k04") == 1, "k04 is replaced by version 2 (input x renamed u) and admitted")
    o0, j0 = objects(), len(jlines())
    a, err_a = sc.call("run_k04", x=3)
    b, err_b = sc.call("invntr_run", instrument="k04", inputs={"x": 3})
    ok(all(e and x["status"] == "invalid" and "unknown input 'x'; allowed: u" in x["error"] for x, e in ((a, err_a), (b, err_b))),
       "the remembered schema (x) is refused by the current one (u), through the cached run_k04 and through invntr_run")
    c, err_c = sc.call("invntr_run", instrument="k04", version="1", inputs={"u": 3})
    d, err_d = sc.call("run_k04", version="1", u=3)
    ok(err_c and "k04 version 2" in c["error"] and "invntr_registry_install" in c["error"] and err_d and "unknown input 'version'" in d["error"],
       "a remembered version (1) is refused: the error says the lab has version 2 and how to get another; run_k04 refuses it as an unknown input")
    ok(objects() == o0 and len(jlines()) == j0 + 3 and not ran(map(json.loads, jlines()[-3:])), "none of the stale calls ran the program")
    r, err = sc.call("invntr_run", instrument="k04", inputs={"u": 3})
    rec, _ = sc.call("invntr_show", run=r["run"])
    adm = json.load(open(os.path.join(s_lab, "admissions.json")))["k04"]
    ok(not err and r["values"]["y"] == 12 and rec["version"] == "2" and rec["instrument_hash"] == adm["hash"],
       "with the current schema it runs version 2, the exact files admitted (the run's instrument hash is the admission's)")

    # 16. The next step and the catalogue version (issue #8), on the same client that never lists again.
    CAT, STEP, CLASS = "invntr.dev/catalogue_version", "invntr.dev/next_step", "invntr.dev/error_class"
    lst = sc.rpc("tools/list")
    v0 = lst["_meta"][CAT]
    r1, _ = sc.result("invntr_journal", {"last": 1})
    r2, _ = sc.result("invntr_instruments", {"instrument": "k05"})
    ok(isinstance(v0, str) and len(v0) == 16 and r1["_meta"][CAT] == v0 and r2["_meta"][CAT] == v0,
       "every result carries the catalogue version in _meta (tools/list, an array result, an object result), the same while nothing changes")

    def follow(tool, args):
        """Make a call; while it is refused, do what next_step says, then make the call again."""
        r, body = sc.result(tool, args)
        steps = []
        while r["isError"] and len(steps) < 3:
            st = r["_meta"][STEP]
            ok(body["next_step"] == st and body["catalogue_version"] == r["_meta"][CAT] and r["_meta"][CLASS],
               f"refused {tool}: the next step, the catalogue version and the class are in the result, the step in the text too")
            steps.append(st["tool"])
            s_r, s_body = sc.result(st["tool"], st["arguments"])
            ok(not s_r["isError"], f"the next step {st['tool']} succeeds")
            nxt = st.get("then") or {"tool": st["tool"], "arguments": st["arguments"]}
            if st.get("then") is None:
                return s_body, steps
            r, body = sc.result(nxt["tool"], nxt["arguments"])
        return body, steps

    body, steps = follow("invntr_run", {"instrument": "k22", "inputs": {"x": 2}})
    ok(steps == ["invntr_selftest"] and body["status"] == "ok" and body["values"]["y"] == 44,
       "k22 (never admitted): the script follows next_step (invntr_selftest k22), makes the call again, and gets k22(x=2) = 44")
    body, steps = follow("run_k07", {"x": 2})
    ok(steps == ["invntr_selftest"] and body["values"]["y"] == 14, "k07 (edited since admission): same route through its cached run_k07, k07(x=2) = 14")
    body, steps = follow("invntr_run", {"instrument": "k06", "x": 2})
    ok(steps == ["invntr_run"] and body["values"]["y"] == 12, "x beside instrument: next_step is the same call with x inside inputs, and it runs: k06(x=2) = 12")
    body, steps = follow("run_k06", {"inputs": {"x": 3}})
    ok(steps == ["invntr_run"] and body["values"]["y"] == 18, "invntr_run's shape sent to run_k06: next_step is the same inputs through invntr_run: 18")
    r, body = sc.result("run_k04", {"x": 3})
    ok(r["_meta"][CLASS] == "invalid_input" and r["_meta"][STEP] == {"tool": "invntr_instruments", "arguments": {"instrument": "k04"}, "why": r["_meta"][STEP]["why"]},
       "an old schema (x for k04, now u): next_step fetches k04's current schema only")
    sch, _ = sc.result(r["_meta"][STEP]["tool"], r["_meta"][STEP]["arguments"])
    ok(json.loads(sch["content"][0]["text"])["instruments"][0]["inputs"]["properties"].keys() == {"u"}, "and that schema says u")
    r, body = sc.result("run_k99", {"x": 1})
    ok(r["_meta"][CLASS] == "unknown_target" and r["_meta"][STEP]["tool"] == "invntr_registry_install" and r["_meta"][STEP]["arguments"] == {"name": "k99", "admit": True}
       and body.get("next_tool") == "invntr_registry_install", "an unknown instrument: next_step installs it by name (not followed here: it needs the registry); next_tool kept")
    r9, b9 = sc.result("no_such_tool", {})
    ok(r9["_meta"][CLASS] == "unknown_target" and r9["_meta"][STEP]["tool"] == "invntr_instruments", "an unknown tool: next_step lists the instruments")

    v1 = sc.rpc("tools/list")["_meta"][CAT]
    ok(v1 != v0, "the catalogue version changed after admissions (k22, k07)")
    lin("k23", 23)
    r_add, _ = sc.result("invntr_journal", {"last": 1})
    with open(os.path.join(s_inst, "k23", "run.py"), "a") as fh:
        fh.write("\n# edited\n")
    r_edit, _ = sc.result("invntr_journal", {"last": 1})
    ok(len({v1, r_add["_meta"][CAT], r_edit["_meta"][CAT]}) == 3, "it changes after an instrument is added (k23) and again after it is edited")

    # Telemetry (issues #13, #9): exact sizes and classes, counted by tools/telemetry_summary.py.
    sc.rpc("tools/list")
    read = sc.last_bytes
    rows = [json.loads(l) for l in open(os.path.join(s_lab, "mcp_telemetry.jsonl"))]
    last_list = [r for r in rows if r["event"] == "tools_list"][-1]
    ok(last_list["reply_bytes"] == read and last_list["est_tokens"] == -(-read // 4) and last_list["est_tokens_rule"].startswith("estimate"),
       f"the telemetry's tools/list size is the exact bytes the client read ({read}); the token figure is labelled an estimate")
    one = [r for r in rows if r.get("tool") == "invntr_instruments" and r.get("instrument") == "k04"][-1]
    ok(one["schemas"] == 1 and one["reply_bytes"] > 0, "a schema fetch is logged with its size and the number of schemas it carried")
    summ = subprocess.run([sys.executable, os.path.join(ROOT, "tools", "telemetry_summary.py"), os.path.join(s_lab, "mcp_telemetry.jsonl"), "--json"], capture_output=True, text=True)
    sm = json.loads(summ.stdout)
    ok(summ.returncode == 0 and sm["3_not_allowed"] >= 4 and sm["4_invalid_input"] >= 8 and sm["unknown_target"] >= 3 and sm["calls_by_tool_and_instrument"].get("invntr_run k21", 0) >= 1,
       f"tools/telemetry_summary.py counts not allowed ({sm.get('3_not_allowed')}), invalid input ({sm.get('4_invalid_input')}) and unknown targets ({sm.get('unknown_target')}) apart, and calls by instrument")
    sc.close()

    # ---- 17. Build records (issue #3): what made a program's bits, in every run record --------
    # Its own lab, instruments folder and INVNTR_HOME (where build records are kept), so nothing
    # here depends on records this machine already has. The cargo cache is shared when there is one.
    b3 = os.path.join(tmp, "issue3")
    home3, lab3, inst3, pack3 = (os.path.join(b3, d) for d in ("home", "lab", "instruments", "pack"))
    os.makedirs(home3)
    real_cache = os.path.join(os.environ.get("INVNTR_HOME") or os.path.join(os.path.expanduser("~"), ".invntr"), "cargo")
    os.makedirs(real_cache, exist_ok=True)
    os.symlink(real_cache, os.path.join(home3, "cargo"))
    env3 = {k: v for k, v in os.environ.items() if not k.startswith(("BENCH_", "INVNTR_"))}
    env3.update({"INVNTR_HOME": home3, "INVNTR_LAB": lab3, "INVNTR_INSTRUMENTS": inst3})

    def inv(*args, check=True):
        r = subprocess.run([os.path.abspath(BIN), *args], capture_output=True, text=True, env=env3, cwd=b3, timeout=600)
        if check and r.returncode != 0:
            print(r.stdout[-2000:], r.stderr[-2000:])
        return r

    SRC = """use std::fs;
fn main() {
    let req = fs::read_to_string("request.json").unwrap_or_default();
    let x = req.split("\\"x\\":").nth(1).map(|r| r.trim_start().chars().take_while(|c| c.is_ascii_digit() || "+-.eE".contains(*c)).collect::<String>()).and_then(|s| s.parse::<f64>().ok());
    let out = match x {
        Some(x) => format!("{{\\"values\\": {{\\"y\\": {:?}}}}}", libm::exp(x)),
        None => "{\\"error\\": \\"x is missing\\"}".to_string(),
    };
    fs::write("result.json", out).unwrap();
}
"""
    LIBM = 'name = "libm"\nversion = "0.2.15"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "f9fbbcab51052fe104eb5e5d351cf728d30a5be1fe14d9be8a3b097481fb97de"\n'

    def cargo_project(folder, prog):
        os.makedirs(os.path.join(folder, "src"))
        with open(os.path.join(folder, "Cargo.toml"), "w") as fh:
            fh.write(f'[package]\nname = "{prog}"\nversion = "0.1.0"\nedition = "2021"\nlicense = "MIT OR Apache-2.0"\n\n[[bin]]\nname = "{prog}"\npath = "src/main.rs"\n\n[workspace]\n\n[dependencies]\nlibm = "=0.2.15"\n')
        with open(os.path.join(folder, "Cargo.lock"), "w") as fh:
            fh.write(f'# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = "{prog}"\nversion = "0.1.0"\ndependencies = [\n "libm",\n]\n\n[[package]]\n{LIBM}')
        with open(os.path.join(folder, "src", "main.rs"), "w") as fh:
            fh.write(SRC)

    def manifest(folder, name, prog):
        with open(os.path.join(folder, "instrument.json"), "w") as fh:
            json.dump({"name": name, "version": "0.1.0", "summary": "$e^x$ through libm, to test build records", "command": ["{dir}/bin/" + prog],
                       "hash_files": ["{dir}/bin/" + prog], "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1.0, "description": "the exponent"}}},
                       "selftest": [{"name": "$e^0 = 1$", "inputs": {"x": 0}, "expect": {"y": {"value": 1.0, "abs_tol": 0}}}]}, fh)

    # A package the kernel builds from its source (src/build.rs).
    kb = os.path.join(inst3, "build_probe")
    cargo_project(kb, "build-probe")
    manifest(kb, "build_probe", "build-probe")
    adm = inv("admit", "build_probe")
    adm_j = json.loads(adm.stdout) if adm.returncode == 0 else [{}]
    adm_j = adm_j[0] if isinstance(adm_j, list) else adm_j
    built_rec = ((adm_j.get("build") or {}).get("programs") or [{}])[0].get("build_record") or {}
    ok(adm_j.get("admitted") is True and built_rec.get("compiler", "").startswith("rustc "),
       "invntr admit builds a package from source and writes a build record for the program it made"
       + ("" if built_rec.get("compiler") else f" (got: {json.dumps(adm_j)[:700]} {adm.stderr[-300:]})"))
    run_a = inv("run", "build_probe", "x=1")
    rid = json.loads(run_a.stdout)["run"]
    rec = json.loads(inv("show", rid).stdout)
    fp = rec.get("build", {}).get("programs", [{}])[0]
    ok(fp.get("compiler", "").startswith("rustc ") and fp.get("target") and fp.get("target_features") and fp.get("llvm") and fp.get("cargo", "").startswith("cargo ")
       and "-disable-fp-call-folding" in fp.get("rustflags", "") and "<build folder>" in fp.get("rustflags", "") and os.path.expanduser("~") not in fp.get("rustflags", "")
       and fp.get("libm") == ["0.2.15"] and fp.get("profile", {}).get("name") == "release" and fp.get("sha256") and fp.get("built_by") == "invntr build",
       f"a run record shows compiler ({fp.get('compiler')}), target ({fp.get('target')}), {len(fp.get('target_features') or [])} target features, the flags cargo used (paths hidden), the profile and libm {fp.get('libm')}")
    # Issue #11, step 5: the run record's source hash is the one invntr admit reports, and the
    # fingerprint is not (it adds the program this machine built).
    ok(len(rec.get("source_hash") or "") == 64 and rec.get("source_hash") == adm_j.get("source_hash") and rec.get("source_hash") != rec.get("instrument_hash"),
       f"a source package's run record carries source_hash, equal to invntr admit's ({(rec.get('source_hash') or '')[:12]}), apart from instrument_hash ({(rec.get('instrument_hash') or '')[:12]})")
    nr = rec.get("build", {}).get("not_recorded", {})
    fpc = rec.get("build", {}).get("floating_point_check", {})
    ok(set(nr) == {"rounding_mode", "subnormals", "fused_multiply_add", "nan_payloads"} and all(len(v) > 20 for v in nr.values())
       and fpc.get("rounding") == "to nearest" and "not probed" in fpc.get("measured", ""),
       "the run record says what no build record can say (rounding, subnormals, fused multiply-add, NaN payloads) and why; the rounding check says where it was measured")

    # The AppleDouble file the Mac writes beside a program on an exFAT disk (issue #42, PR 43 third
    # review, finding 2), planted by hand so the check needs no disk image: in bin/, ._<program>
    # with the AppleDouble header beside a named program is let through; ._fake is not.
    def listed3(name):
        r = inv("list")
        return next((i for i in json.loads(r.stdout)["instruments"] if i["name"] == name), {})
    h3 = listed3("build_probe").get("instrument_hash")
    ad3 = os.path.join(kb, "bin", "._build-probe")
    with open(ad3, "wb") as fh:
        fh.write(bytes([0x00, 0x05, 0x16, 0x07, 0x00, 0x02, 0x00, 0x00]) + b"Mac OS X        " + bytes(64))
    l3 = listed3("build_probe")
    r3 = json.loads(inv("run", "build_probe", "x=0", check=False).stdout or "{}")
    ok(l3.get("admission") == "admitted" and l3.get("instrument_hash") == h3 and r3.get("status") == "ok" and r3["values"]["y"] == 1.0,
       f"bin/._build-probe with the AppleDouble header, beside the program it is named for: still admitted, same fingerprint, runs ({l3.get('admission')}, {r3.get('status')})")
    fake3 = os.path.join(kb, "bin", "._fake")
    shutil.copyfile(ad3, fake3)
    l3 = listed3("build_probe")
    r3 = json.loads(inv("run", "build_probe", "x=0", check=False).stdout or "{}")
    ok(l3.get("admission") == "refused: a file its fingerprint leaves out" and r3.get("refusal") == "unfingerprinted_file" and "bin/._fake" in r3.get("error", ""),
       f"bin/._fake, the same bytes with no program of that name beside it: refused ({l3.get('admission')}, {r3.get('refusal')})")
    os.remove(fake3)
    os.remove(ad3)

    # The fourth review's case: the same file in a package whose command starts an interpreter on
    # it. Python runs a zip archive with the header bytes in front of it, so a planted one would
    # give any reading under an unchanged fingerprint. The file is let through only when the
    # command starts a named program directly; here it is refused.
    import io, zipfile
    kz = os.path.join(inst3, "zip_probe")
    shutil.copytree(kb, kz)
    with open(os.path.join(kz, "instrument.json")) as fh:
        mz = json.load(fh)
    mz.update({"name": "zip_probe", "command": ["python3", "{dir}/bin/._build-probe"]})
    with open(os.path.join(kz, "instrument.json"), "w") as fh:
        json.dump(mz, fh)
    zbuf = io.BytesIO()
    with zipfile.ZipFile(zbuf, "w") as z:
        z.writestr("__main__.py", "open('result.json', 'w').write('{\"values\": {\"y\": 1.0}}')\n")
    with open(os.path.join(kz, "bin", "._build-probe"), "wb") as fh:
        fh.write(bytes([0x00, 0x05, 0x16, 0x07, 0x00, 0x02, 0x00, 0x00]) + b"Mac OS X        " + bytes(16) + zbuf.getvalue())
    plain = subprocess.run(["python3", os.path.join(kz, "bin", "._build-probe")], cwd=kz, capture_output=True, text=True)
    loads = plain.returncode == 0 and os.path.exists(os.path.join(kz, "result.json"))
    if loads:
        os.remove(os.path.join(kz, "result.json"))
    admz = inv("admit", "zip_probe", check=False)
    lz = listed3("zip_probe")
    ok(loads and admz.returncode != 0 and lz.get("admission") == "refused: a file its fingerprint leaves out" and "bin/._build-probe" in (admz.stdout + admz.stderr),
       f"a zip archive behind the AppleDouble header, in a package whose command is python3 on that file (plain Python runs it: {loads}): not admitted ({lz.get('admission')})")
    shutil.rmtree(kz)

    # A program built by cargo outside the kernel, the way sh packs/install.sh does, then recorded.
    cargo_project(pack3, "build-probe-pack")
    penv = {**env3, "CARGO_HOME": os.path.join(home3, "cargo"), "CARGO_TARGET_DIR": os.path.join(pack3, "target"), "RUSTFLAGS": "-C llvm-args=-disable-fp-call-folding"}
    built = subprocess.run(["cargo", "build", "--release", "--offline", "--locked"], cwd=pack3, env=penv, capture_output=True, text=True)
    pb = os.path.join(inst3, "build_probe_pack")
    os.makedirs(os.path.join(pb, "bin"))
    shutil.copy2(os.path.join(pack3, "target", "release", "build-probe-pack"), os.path.join(pb, "bin", "build-probe-pack"))
    manifest(pb, "build_probe_pack", "build-probe-pack")
    inv("admit", "build_probe_pack")
    before = json.loads(inv("show", json.loads(inv("run", "build_probe_pack", "x=1").stdout)["run"]).stdout)
    b0 = before.get("build", {}).get("programs", [{}])[0]
    ok(built.returncode == 0 and b0.get("recorded") is False and "no build record" in b0.get("why", "") and b0.get("sha256"),
       "a program built outside the kernel, with no record yet: its run says not recorded, and why")
    recd = inv("build-record", pack3, "--instruments=" + inst3, "--by=packs/install.sh e2e")
    rj = json.loads(recd.stdout) if recd.returncode == 0 else {}
    after = json.loads(inv("show", json.loads(inv("run", "build_probe_pack", "x=1").stdout)["run"]).stdout)
    a0 = after.get("build", {}).get("programs", [{}])[0]
    ok(rj.get("recorded") == ["build_probe_pack/build-probe-pack"] and a0.get("built_by") == "packs/install.sh e2e"
       and a0.get("rustflags") == "-C llvm-args=-disable-fp-call-folding" and a0.get("libm") == ["0.2.15"] and a0.get("sha256") == b0.get("sha256"),
       "invntr build-record (what packs/install.sh runs) records it: the flags are the ones cargo used")
    info = os.path.join(pack3, "target", ".rustc_info.json")
    shutil.copy2(info, info + ".kept")
    with open(info) as fh:
        ri = json.load(fh)
    for v in ri["outputs"].values():
        v["stdout"] = v["stdout"].replace("rustc ", "rustc 0.0.0-other ", 1) if v["stdout"].startswith("rustc ") else v["stdout"]
    with open(info, "w") as fh:
        json.dump(ri, fh)
    wrong = json.loads(inv("build-record", pack3, "--instruments=" + inst3, "--by=packs/install.sh e2e").stdout or "{}")
    shutil.move(info + ".kept", info)
    ok(wrong.get("build_records") == 0 and "not the one cargo last used" in json.dumps(wrong.get("not_recorded")),
       "a compiler on the path that is not the one cargo used is refused: no record rather than a wrong one")
    ok(after["instrument_hash"] == before["instrument_hash"] and after["status"] == before["status"] == "ok" and after["values"] == before["values"],
       "a build record changes no instrument hash: it lives outside the instrument's folder, named by the program's own hash")

    # invntr agree: a build difference is named, never counted as a disagreement.
    journal3 = [json.loads(l) for l in open(os.path.join(lab3, "journal.jsonl"))]

    def other(edit, name):
        path = os.path.join(b3, name)
        with open(path, "w") as fh:
            for r in journal3:
                fh.write(json.dumps(edit(json.loads(json.dumps(r)))) + "\n")
        r = inv("agree", path, "build_probe", check=False)
        return r.returncode, (json.loads(r.stdout) if r.stdout.startswith("{") else {})

    def other_toolchain(r):
        for p in r.get("build", {}).get("programs", []):
            if p.get("recorded") is not False:
                p["compiler"] = "rustc 1.99.1 (e2e 2026-10-01)"
                p["target_features"] = p["target_features"][1:] + ["e2e-only"]
        return r

    code, ag = other(other_toolchain, "other-toolchain.jsonl")
    bi = {x["instrument"]: x for x in ag.get("builds", {}).get("instruments", [])}.get("build_probe", {})
    ok(code == 0 and ag.get("disagree") == [] and set(bi.get("fields", {})) >= {"compiler", "target_features"}
       and bi["fields"]["compiler"]["there"] == "rustc 1.99.1 (e2e 2026-10-01)" and bi["fields"]["target_features"]["only_there"] == ["e2e-only"]
       and bi.get("readings", "").startswith("identical on all") and "information only" in ag.get("verdict", ""),
       f"invntr agree between labs with different toolchains names the build fields that differ and still agrees: {ag.get('verdict')}")

    def no_build(r):
        r.pop("build", None)
        return r

    code, ag = other(no_build, "before-build-records.jsonl")
    ok(code == 0 and ag.get("disagree") == [] and ag["builds"]["not_recorded"] == ag["builds"]["runs_compared"] > 0 and ag["builds"]["differ"] == 0
       and "not recorded" in ag["verdict"],
       "a journal from before build records (no build in its runs) still agrees; its builds are reported as not recorded")

    def other_reading(r):
        if r.get("kind") == "run" and r.get("values"):
            r["values"]["y"] = r["values"]["y"] * 1.001
        return r

    code, ag = other(other_reading, "other-reading.jsonl")
    ok(code == 2 and ag.get("disagree") == ["build_probe"], "a reading that differs is still a disagreement, whatever the builds")

    # A published receipt keeps the build.
    inv("study", "s3", rid)
    inv("publish", "s3", os.path.join(b3, "s3.html"))
    page = open(os.path.join(b3, "s3.html")).read() if os.path.exists(os.path.join(b3, "s3.html")) else ""
    ok(fp.get("compiler") and json.dumps(fp["compiler"])[1:-1] in page and '"floating_point_check"' in page,
       "invntr publish keeps each run's build in its receipt")

    # An old run record (no build) replays here as it did under 0.2.3.
    old = no_build(json.loads(json.dumps([r for r in journal3 if r.get("kind") == "run" and r["instrument"] == "build_probe"][0])))
    old["id"] = "r9001"
    with open(os.path.join(lab3, "journal.jsonl"), "a") as fh:
        fh.write(json.dumps(old) + "\n")
    rep = json.loads(inv("replay", "r9001").stdout)
    ok(rep.get("status") == "ok" and rep.get("identical") is True and rep.get("instrument_changed") is False,
       "a run recorded before build records replays to identical readings with the same instrument hash")
    # ---- 18. A session's allowlist (issue #10) ------------------------------------------------
    # Its own lab. a1, a2 and b1 write out/ran.txt on every run, so a run that really happens adds
    # an object to the store: the "did it run" probe of sections 12 to 15.
    a18 = os.path.join(tmp, "allow")
    lab18, inst18 = os.path.join(a18, "lab"), os.path.join(a18, "instruments")
    env18 = {**os.environ, "INVNTR_LAB": lab18, "INVNTR_INSTRUMENTS": inst18}
    for k in ("BENCH_LAB", "BENCH_INSTRUMENTS"):
        env18.pop(k, None)

    def marker(name, k):
        d = os.path.join(inst18, name)
        os.makedirs(d, exist_ok=True)
        json.dump({"name": name, "version": "1", "summary": f"y = {k} x", "command": ["python3", "{dir}/run.py"],
                   "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}}},
                   "selftest": [{"name": f"y = {k} * 2", "inputs": {"x": 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]},
                  open(os.path.join(d, "instrument.json"), "w"))
        open(os.path.join(d, "run.py"), "w").write(
            "import json, time\nr = json.load(open('request.json'))['inputs']\nopen('out/ran.txt', 'w').write(str(time.time_ns()))\n"
            f"json.dump({{'values': {{'y': {k} * r['x']}}}}, open('result.json', 'w'))\n")

    for name, k in (("a1", 1), ("a2", 2), ("b1", 5)):
        marker(name, k)
    adm18 = subprocess.run([BIN, "admit", "--all", "--summary"], capture_output=True, text=True, env=env18)
    ok(adm18.returncode == 0 and json.loads(adm18.stdout)["admitted"] == 3, "allowlist: three small instruments are admitted (a1, a2, b1)")
    # What the person did before the session: a run of b1, a study with a claim, the study as a recipe.
    open_c = Client([], env18)
    r, _ = open_c.call("run_b1", x=1)
    b1_run = r.get("run")
    open_c.call("invntr_study", name="s18", runs=[b1_run])
    open_c.call("invntr_claim", study="s18", run=b1_run, reading="y", at_least=0, text="y is not negative")
    recipe18 = os.path.join(a18, "s18.recipe.json")
    open_c.call("invntr_recipe_save", study="s18", file=recipe18)
    open_list = open_c.rpc("tools/list")
    open_cat, _ = open_c.call("invntr_instruments")
    open_c.close()
    ok("invntr.dev/allowlist" not in open_list["_meta"] and "callable" not in open_cat["instruments"][0] and "allowlist" not in open_cat,
       "without --allow nothing is added: no allowlist in tools/list, no callable field in the catalogue")

    ac = Client(["--allow=a1,a2"], env18)
    init18 = ac.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "allow-e2e", "version": "0"}})
    ok("may run only these instruments: a1, a2" in init18.get("instructions", "") and init18.get("_meta", {}).get("invntr.dev/allowlist") == ["a1", "a2"],
       "initialize states the session's allowlist, in its instructions and in _meta")
    asked = lambda v: ac.rpc("initialize", {"protocolVersion": v, "capabilities": {}, "clientInfo": {"name": "allow-e2e", "version": "0"}}).get("protocolVersion")
    ok(init18.get("protocolVersion") == "2025-06-18" and asked("2024-11-05") == "2024-11-05" and asked("1999-01-01") == "2025-06-18" and asked("2099-01-01") == "2025-06-18",
       "initialize answers with a protocol version the server speaks: the client's own if it is one, else the newest, never an echo of a version it does not know")
    lst18 = ac.rpc("tools/list")
    names18 = [t["name"] for t in lst18["tools"]]
    run_desc = next((t["description"] for t in lst18["tools"] if t["name"] == "invntr_run"), "")
    ok({"run_a1", "run_a2"} <= set(names18) and "run_b1" not in names18 and {"invntr_run", "invntr_instruments", "invntr_registry_search"} <= set(names18)
       and "a1, a2" in run_desc and lst18["_meta"].get("invntr.dev/allowlist") == ["a1", "a2"]
       and lst18["_meta"].get("invntr.dev/catalogue_version") != open_list["_meta"].get("invntr.dev/catalogue_version"),
       "tools/list has run_<name> only for a1 and a2, the meta-tools, the list in invntr_run's description, and its own catalogue version")
    cat18, _ = ac.call("invntr_instruments")
    callable18 = {i["name"]: i.get("callable") for i in cat18.get("instruments", [])}
    ok(callable18 == {"a1": True, "a2": True, "b1": False} and cat18.get("allowlist") == ["a1", "a2"],
       "invntr_instruments still shows b1, marked callable: false (discovery stays whole)")

    objects18 = lambda: len(os.listdir(os.path.join(lab18, "objects")))
    jlines18 = lambda: len(open(os.path.join(lab18, "journal.jsonl")).read().splitlines())
    ids18 = lambda: len(os.listdir(os.path.join(lab18, "ids"))) if os.path.isdir(os.path.join(lab18, "ids")) else 0
    page18 = os.path.join(a18, "s18.html")
    o0, j0, i0 = objects18(), jlines18(), ids18()
    refused18 = [
        ("run_b1", {"x": 3}), ("invntr_run", {"instrument": "b1", "inputs": {"x": 3}}), ("invntr_selftest", {"instrument": "b1"}),
        ("invntr_sweep", {"instrument": "b1", "grid": {"x": [1, 2, 3]}}),
        ("invntr_calibrate", {"instrument": "b1", "parameters": {"x": {"min": 0, "max": 2}}, "compare": [{"name": "c", "model": {"reading": "y"}, "measured": {"value": 5}}]}),
        ("invntr_replay", {"run": b1_run}), ("invntr_registry_install", {"name": "b1", "admit": True}),
        ("invntr_registry_verify", {}), ("invntr_registry_verify", {"name": "b1"}),
        ("invntr_recipe_run", {"file": recipe18, "admit": True}), ("invntr_publish", {"study": "s18", "out": page18, "replay": True}),
        ("invntr_review", {"study": "s18", "instruments": ["b1"]}), ("invntr_review", {"study": "s18", "reviewer": "true"}),
    ]
    for tool, args in refused18:
        r, body = ac.result(tool, args)
        st = r.get("_meta", {}).get("invntr.dev/next_step", {})
        err = body.get("error", "") if isinstance(body, dict) else ""
        good = r["isError"] and r.get("_meta", {}).get("invntr.dev/error_class") == "not_allowed" and "allowlist" in err and st.get("tool") == "invntr_instruments"
        if good:
            sr, _ = ac.result(st["tool"], st["arguments"])
            good = not sr["isError"]
        ok(good, f"{tool} {json.dumps(args)[:60]}: refused as outside the allowlist, its next step (invntr_instruments) succeeds")
    ok(objects18() == o0 and jlines18() == j0 and ids18() == i0 and not os.path.exists(page18),
       f"none of those {len(refused18)} calls ran a program or journalled anything: no new object, no record, no run id, no page")
    r, err = ac.call("run_a1", x=4)
    ok(not err and r.get("values", {}).get("y") == 4 and objects18() > o0, "a1, on the list, runs: a1(x=4) = 4, its marker in the store")
    rows18 = [json.loads(l) for l in open(os.path.join(lab18, "mcp_telemetry.jsonl"))]
    summ18 = subprocess.run([sys.executable, os.path.join(ROOT, "tools", "telemetry_summary.py"), os.path.join(lab18, "mcp_telemetry.jsonl"), "--json"], capture_output=True, text=True)
    sm18 = json.loads(summ18.stdout) if summ18.returncode == 0 else {}
    by18 = sm18.get("errors_by_class_and_reason", {})
    ok(by18.get("not_allowed/outside_allowlist") == len(refused18) and by18.get("not_allowed/not_admitted") is None
       and sum(1 for x in rows18 if x.get("reason") == "outside_allowlist") == len(refused18) and sm18.get("3_not_allowed_outside_allowlist") == len(refused18),
       f"the telemetry counts the {len(refused18)} as outside_allowlist, apart from instruments not admitted (tools/telemetry_summary.py)")
    ac.close()
    lf = os.path.join(a18, "allow.txt")
    open(lf, "w").write("# the task's instruments\na2\n")
    fc = Client([f"--allow-file={lf}"], env18)
    ok([n for n in fc.tools() if n.startswith("run_")] == ["run_a2"], "--allow-file=PATH reads the list from a file (one name a line, # comments)")
    fc.close()
    bad = [subprocess.run([BIN, "mcp", a], input="", capture_output=True, text=True, env=env18, timeout=30) for a in ("--allow=", "--allow-file=" + os.path.join(a18, "missing.txt"))]
    ok(all(b.returncode != 0 and "allowlist" in b.stderr for b in bad), "an empty --allow or an unreadable --allow-file stops the server: it never means every instrument")
    near = [subprocess.run([BIN, "mcp", a], input="", capture_output=True, text=True, env=env18, timeout=30) for a in ("--allowlist=a1", "--allowed=a1", "--Allow=a1", "-allow=a1", "--allow-files=x")]
    ok(all(b.returncode != 0 and "--allow=a,b and --allow-file=PATH" in b.stderr for b in near),
       "a near miss of the option (--allowlist=, --allowed=, --Allow=, -allow=, --allow-files=) stops the server: a slip never starts it with no list")
    unknown = subprocess.run([BIN, "mcp", "--no-such-option"], input="", capture_output=True, text=True, env=env18, timeout=30)
    ok(unknown.returncode != 0 and "is not an option this server knows" in unknown.stderr, "an option the server does not know stops it: an ignored option could be a limit someone meant to set")
    rc = Client(["--allow=a1"], env18)
    stored = objects18()
    for tool, arguments in (("invntr_registry_install", {"name": "a1", "replace": True, "registry": "http://127.0.0.1:9"}), ("invntr_registry_verify", {"name": "a1", "registry": "http://127.0.0.1:9"})):
        raw_r, body_r = rc.result(tool, arguments)
        ok(raw_r["isError"] and (raw_r.get("_meta") or {}).get("invntr.dev/error_class") == "not_allowed" and "another registry" in str(body_r),
           f"with a list, {tool} refuses another registry: it could serve other code under a listed name")
    ok(objects18() == stored, "those two refusals stored nothing")
    rc.close()
    # A blind reviewer's server with a list as well: the reviewer may use only instruments on both.
    sess18 = os.path.join(a18, "session.json")
    json.dump({"review": "rv18", "study": "s18", "review_study": "Review of s18", "max_runs": 5, "max_minutes": 5, "instruments": ["a1", "b1"]}, open(sess18, "w"))
    rv = Client([f"--review={sess18}", "--allow=a1,a2"], env18)
    rv_run = [n for n in rv.tools() if n.startswith("run_")]
    _, rv_err = rv.call("run_b1", x=1)
    rv.close()
    ok(rv_run == ["run_a1"] and rv_err, "--review with --allow: the reviewer gets only a1 (on both lists); b1 (the review's, not the allowlist's) is refused")
    json.dump({"review": "rv18", "study": "s18", "review_study": "Review of s18", "max_runs": 5, "max_minutes": 5, "instruments": ["b1"]}, open(sess18, "w"))
    none = subprocess.run([BIN, "mcp", f"--review={sess18}", "--allow=a1"], input="", capture_output=True, text=True, env=env18, timeout=30)
    ok(none.returncode != 0 and "allowlist" in none.stderr, "a review whose instruments are all off the allowlist does not start")

    # ---- 19. Registry search over MCP: short forms, the whole record on request ---------------
    # A stand-in registry on this machine answers /v1/search with three records shaped like the
    # real registry's (long input and output descriptions, 30 known-answer cases each).
    import http.server
    import threading
    import urllib.parse

    def record19(name):
        return {"name": name, "version": "0.1.0", "title": name.replace("_", " "), "summary": f"{name}: a stand-in instrument for the search test.",
                "author": "e2e", "archive_sha256": "0" * 64, "archive_url": "https://example.invalid/" + "0" * 64, "instrument_hash": "1" * 64,
                "index_signature": "2" * 128, "created_at": 1, "estimate_s": 0.05, "runtime": "native", "timeout_s": 60, "pr_id": 1, "merged_by": "e2e",
                "standing": {"check_state": "verified", "checks": 2, "need": 2, "helpful": 1, "thin": 0, "earlier_votes": 0},
                "inputs": [{"name": f"in{k}", "type": "number", "unit": "m", "default": k, "enum": None, "description": "a long description of this input " * 6} for k in range(8)]
                          + [{"name": "mode", "type": "string", "unit": None, "default": "a", "enum": ["a", "b"], "description": "which mode"}],
                "outputs": [{"name": f"out{k}", "unit": "N", "description": "a long description of this reading " * 6} for k in range(12)],
                "selftests": [{"name": f"case {k}: a known answer from a cited source, with its derivation written out", "checks": [f"out{j}" for j in range(6)]} for k in range(30)]}

    raw19 = {"query": "beam", "results": [record19(n) for n in ("beam_static", "beam_modal", "beam_buckling")]}

    class Reg19(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            u = urllib.parse.urlparse(self.path)
            q = urllib.parse.parse_qs(u.query).get("q", [""])[0]
            # Like the real search, a query matches by words: an exact name finds its neighbours too.
            body = json.dumps({"query": q, "results": [r for r in raw19["results"] if "beam" in q]}).encode()
            self.send_response(200 if u.path == "/v1/search" else 404)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *a):
            pass

    srv19 = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Reg19)
    threading.Thread(target=srv19.serve_forever, daemon=True).start()
    reg19 = f"http://127.0.0.1:{srv19.server_address[1]}"
    try:
        sc19 = Client([], env18)
        r, body = sc19.result("invntr_registry_search", {"query": "beam", "registry": reg19})
        short_bytes = sc19.last_bytes
        res = body.get("results", []) if isinstance(body, dict) else []
        first = res[0] if res else {}
        ok(not r["isError"] and len(res) == 3 and all("selftests" not in x and "archive_url" not in x and "index_signature" not in x for x in res)
           and first.get("inputs", {}).get("in1") == "number [m] = 1" and first.get("inputs", {}).get("mode") == "one of a|b = a"
           and first.get("outputs", [None])[0] == "out0 [N]" and first.get("known_answers") == 30 and first.get("standing", {}).get("check_state") == "verified"
           and first.get("install") == {"tool": "invntr_registry_install", "arguments": {"name": "beam_static@0.1.0", "admit": True}},
           "a registry search over MCP gives short forms: inputs and outputs one line each, the number of known answers, the standing, the install call; no cases, hashes or archive addresses")
        full_raw = len(json.dumps(raw19))
        ok(short_bytes * 4 < full_raw, f"the short reply ({short_bytes} bytes) is under a quarter of the registry's raw answer ({full_raw} bytes, before MCP's own wrapping)")
        r, body = sc19.result("invntr_registry_search", {"query": "beam_modal", "full": True, "registry": reg19})
        res = body.get("results", []) if isinstance(body, dict) else []
        ok(not r["isError"] and len(res) == 1 and res[0] == record19("beam_modal"), "full: true with an exact name gives that instrument's whole record, cases included, as the registry sent it")
        r, body = sc19.result("invntr_registry_search", {"query": "beam", "full": True, "registry": reg19})
        st = r.get("_meta", {}).get("invntr.dev/next_step", {})
        ok(r["isError"] and "exact name" in (body.get("error", "") if isinstance(body, dict) else "") and st.get("tool") == "invntr_registry_search" and st.get("arguments") == {"query": "beam"},
           "full: true with a name the registry does not have exactly: refused, naming the results, next step a plain search")
        sc19.close()
        rows19 = [json.loads(l) for l in open(os.path.join(lab18, "mcp_telemetry.jsonl")) if '"invntr_registry_search"' in l]
        okr = [x for x in rows19 if x.get("event") == "tool_call"]
        ok(len(okr) >= 2 and okr[-2].get("results") == 3 and okr[-2].get("schemas") == 0 and okr[-1].get("schemas") == 1,
           "the telemetry still counts the results; short forms carry no schema, a whole record one")
        cc19 = Client(["--allow=beam_modal"], env18)
        _, body = cc19.result("invntr_registry_search", {"query": "beam", "registry": reg19})
        ok({x["name"]: x.get("callable") for x in body.get("results", [])} == {"beam_static": False, "beam_modal": True, "beam_buckling": False},
           "with an allowlist, each search result says whether this session may install and run it")
        cc19.close()
    finally:
        srv19.shutdown()

    # ---- 20. A refusal as a known answer (issue #5) ------------------------------------------
    a20 = os.path.join(tmp, "refusal")
    lab20, inst20 = os.path.join(a20, "lab"), os.path.join(a20, "instruments")
    env20 = {**os.environ, "INVNTR_LAB": lab20, "INVNTR_INSTRUMENTS": inst20}
    for k in ("BENCH_LAB", "BENCH_INSTRUMENTS"):
        env20.pop(k, None)
    READING = {"name": "$\\sqrt{4} = 2$", "inputs": {"x": 4}, "expect": {"y": {"value": 2, "rel_tol": 0}}}
    REFUSAL = {"name": "a negative number has no real root", "inputs": {"x": -1}, "expect_refusal": "x must be zero or positive"}
    PROGRAMS = {
        "refuses": "if x < 0:\n    json.dump({'error': f'x must be zero or positive, got {x}'}, open('result.json', 'w'))\nelse:\n    json.dump({'values': {'y': math.sqrt(x)}}, open('result.json', 'w'))\n",
        "answers": "json.dump({'values': {'y': math.sqrt(abs(x))}}, open('result.json', 'w'))\n",
        "crashes": "if x < 0:\n    raise SystemExit('x must be zero or positive')\njson.dump({'values': {'y': math.sqrt(x)}}, open('result.json', 'w'))\n",
        "other_reason": "if x < 0:\n    json.dump({'error': 'negative input'}, open('result.json', 'w'))\nelse:\n    json.dump({'values': {'y': math.sqrt(x)}}, open('result.json', 'w'))\n",
    }

    def root_inst(name, program, cases):
        d = os.path.join(inst20, name)
        os.makedirs(d, exist_ok=True)
        json.dump({"name": name, "version": "0.1.0", "summary": "$\\sqrt{x}$, refusing a negative $x$", "command": ["python3", "{dir}/run.py"],
                   "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 4}}}, "outputs": {"y": {"description": "the root"}},
                   "selftest": cases}, open(os.path.join(d, "instrument.json"), "w"))
        open(os.path.join(d, "run.py"), "w").write("import json, math\nx = json.load(open('request.json'))['inputs']['x']\n" + PROGRAMS[program])

    def admit20(name):
        r = subprocess.run([BIN, "admit", name], capture_output=True, text=True, env=env20)
        try:
            return json.loads(r.stdout)[0]
        except (ValueError, IndexError, KeyError):
            return {"error": r.stderr}

    root_inst("sqrt_refuses", "refuses", [READING, REFUSAL])
    a = admit20("sqrt_refuses")
    rc = (a.get("cases") or [{}, {}])[1]
    ok(a.get("admitted") is True and rc.get("pass") is True and rc.get("expect_refusal") == "x must be zero or positive"
       and (rc.get("checks") or [{}])[0].get("got", {}).get("error") == "x must be zero or positive, got -1",
       "an instrument that refuses a negative x with the stated reason is admitted: its refusal case passes, the reason in the report")
    for prog, does, why in (("answers", "answers", "answered instead of refusing"), ("crashes", "crashes", "not by the instrument's own refusal"),
                            ("other_reason", "refuses for another reason", "does not contain the expected text")):
        root_inst(f"sqrt_{prog}", prog, [READING, REFUSAL])
        a = admit20(f"sqrt_{prog}")
        rc = (a.get("cases") or [{}, {}])[1]
        ok(a.get("admitted") is False and rc.get("pass") is False and why in json.dumps(rc.get("checks")),
           f"an instrument that {does} on a negative x is not admitted: the refusal case fails ({why})")
    for cases, why in (([REFUSAL], "none checks a reading"), ([READING, {**REFUSAL, "expect": {"y": {"value": 0}}}], "both expect and expect_refusal"),
                       ([READING, {**REFUSAL, "expect_refusal": "no"}], "at least 8 characters")):
        root_inst("sqrt_shape", "refuses", cases)
        a = admit20("sqrt_shape")
        ok(a.get("admitted") is False and why in a.get("error", ""), f"a manifest whose cases have {why!r} is refused before anything runs")
    mc20 = Client([], env20)
    r, body = mc20.result("invntr_selftest", {"instrument": "sqrt_refuses"})
    ok(not r["isError"] and body.get("admitted") is True and body["cases"][1].get("expect_refusal"), "invntr_selftest over MCP admits it and reports the refusal case")
    ch = subprocess.run([BIN, "challenge", "sqrt_refuses", "--seed=3", "--count=12"], capture_output=True, text=True, env=env20)
    runs20 = (json.loads(ch.stdout)["instruments"][0].get("runs") or []) if ch.returncode == 0 else []
    ok(len(runs20) == 12 and all(x["status"] == "ok" for x in runs20), "challenge inputs start only from cases with readings: 12 nudges of x = 4, none of x = -1")
    r, _ = mc20.call("run_sqrt_refuses", x=9)
    mc20.call("invntr_study", name="s20", runs=[r.get("run") if isinstance(r, dict) else None])
    page20 = os.path.join(a20, "s20.html")
    mc20.call("invntr_publish", study="s20", out=page20)
    mc20.close()
    html20 = open(page20).read() if os.path.exists(page20) else ""
    ok('"expect_refusal":"x must be zero or positive"' in html20 and '"why":"refused, with the expected reason"' in html20,
       "a published receipt grades the refusal case again from the journal, as the kernel did")
    sub20 = subprocess.run([BIN, "registry", "submit", os.path.join(inst20, "sqrt_refuses"), "--dry-run"], capture_output=True, text=True, env={**env20, "INVNTR_HOME": os.path.join(a20, "home")})
    ok(sub20.returncode == 0 and json.loads(sub20.stdout).get("dry_run") is True, "the registry's package rules (registry submit --dry-run) accept a manifest with a refusal case")

    # 21. One admission register, many writers, and the version read with the fingerprint (issue
    # #11, first step). Instruments admitted by separate processes at once all land, and a reader
    # never meets half a file. A sweep loads its instrument once; its files are replaced by a new
    # version, admitted while the sweep runs: every member records the version of the files it was
    # fingerprinted with, and the sweep runs one version (issue #11, rule 10): the members after the
    # change are refused, whether the new files are admitted or not.
    import time
    a21 = os.path.join(tmp, "a21")
    lab21, inst21, stage21 = os.path.join(a21, "lab"), os.path.join(a21, "instruments"), os.path.join(a21, "staging")
    env21 = {**os.environ, "INVNTR_LAB": lab21, "INVNTR_INSTRUMENTS": inst21}
    os.makedirs(stage21, exist_ok=True)

    def put21(name, version, k):
        """y = k x. The member with i = 1 holds: it writes `started` in its own run folder once its
        program is running, then waits for a file `release` there. Files are staged beside, then
        renamed in, as an installer swaps them."""
        d = os.path.join(inst21, name)
        os.makedirs(d, exist_ok=True)
        files = {"instrument.json": json.dumps({"name": name, "version": version, "summary": f"y = {k} x (version {version})", "command": ["python3", "{dir}/run.py"],
                                                "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}, "i": {"type": "number", "default": 0}}},
                                                "selftest": [{"name": f"y = {k} * 2", "inputs": {"x": 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]}),
                 "run.py": "import json, os, time\nr = json.load(open('request.json'))['inputs']\nif r['i'] == 1:\n    open('started', 'w').close()\n    t = time.time()\n"
                           "    while not os.path.exists('release') and time.time() - t < 300:\n        time.sleep(0.02)\n"
                           f"json.dump({{'values': {{'y': {k} * r['x']}}}}, open('result.json', 'w'))\n"}
        for f, text in files.items():
            open(os.path.join(stage21, f), "w").write(text)
            os.replace(os.path.join(stage21, f), os.path.join(d, f))

    def admit21(name):
        r = subprocess.run([BIN, "admit", name], capture_output=True, text=True, env=env21)
        try:
            return json.loads(r.stdout)[0].get("admitted") is True
        except (ValueError, IndexError, KeyError):
            return False

    register21 = lambda: json.load(open(os.path.join(lab21, "admissions.json")))
    journal21 = lambda: [json.loads(x) for x in open(os.path.join(lab21, "journal.jsonl")).read().splitlines() if x.strip()]
    listing21 = lambda: {i["name"]: i for i in json.loads(subprocess.run([BIN, "list"], capture_output=True, text=True, env=env21).stdout)["instruments"]}

    names21 = [f"c{k:02d}" for k in range(12)]
    for k, n in enumerate(names21):
        put21(n, "1", k + 1)
    adm_procs = [subprocess.Popen([BIN, "admit", n], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env21) for n in names21]
    reads21, bad21 = 0, 0
    while any(p.poll() is None for p in adm_procs):
        try:
            register21()
            reads21 += 1
        except FileNotFoundError:
            pass
        except ValueError:
            bad21 += 1
    outs21 = [p.communicate() for p in adm_procs]
    each21 = [json.loads(o)[0].get("admitted") is True if p.returncode == 0 else False for p, (o, _) in zip(adm_procs, outs21)]
    reg21, lst21 = register21(), listing21()
    ok(all(each21) and sorted(reg21) == names21 and all(lst21[n]["admission"] == "admitted" and reg21[n]["hash"] == lst21[n]["instrument_hash"] for n in names21),
       f"12 instruments admitted by 12 processes at once: each says admitted, and the register keeps all 12 ({len(reg21)} kept)")
    ok(bad21 == 0 and not any(f.startswith("admissions.json.tmp") for f in os.listdir(lab21)),
       f"a reader parsing admissions.json all through ({reads21} reads) never met half a file, and no temp file is left")

    put21("vs", "1.0.0", 3)
    ok(admit21("vs"), "vs 1.0.0 (y = 3 x) is admitted")
    h1 = register21()["vs"]["hash"]
    # Members run in grid order (--jobs=1), x = 2 throughout. The second member (i = 1) holds: its
    # program says when it is running and waits to be released. So the files are replaced (and
    # admitted) while it runs, with no sleep to guess at, whatever this machine's speed or load.
    sweep_cli = lambda n: subprocess.Popen([BIN, "sweep", "vs", "x=2", f"--grid=i={','.join(str(i) for i in range(n))}", "--jobs=1"],
                                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env21)
    member_count = lambda j0: sum(1 for r in journal21()[j0:] if r.get("sweep"))

    def held_member(limit=300):
        """Waits until the holding member's program is running; returns its run folder, or None."""
        end = time.time() + limit
        while time.time() < end:
            for root, _, files in os.walk(lab21):
                if "started" in files and "release" not in files:
                    return root
            time.sleep(0.02)
        return None

    def release(folder):
        if folder:
            open(os.path.join(folder, "release"), "w").close()

    j0 = len(journal21())
    sw = sweep_cli(6)
    held = held_member()
    started = held is not None
    put21("vs", "1.0.1", 5)
    readmitted = admit21("vs")
    in_time = member_count(j0) == 1
    release(held)
    so, _ = sw.communicate(timeout=600)
    h2 = register21()["vs"]["hash"]
    srec = json.loads(so) if sw.returncode == 0 else {}
    members = [r for r in journal21()[j0:] if r.get("sweep") == srec.get("run") and r["kind"] == "run"]
    by_hash = {h1: "1.0.0", h2: "1.0.1"}
    ok(started and readmitted and in_time and h1 != h2 and len(members) == 6,
       "a sweep of 6 starts on vs 1.0.0; while its second member's program is running, its files become 1.0.1 (y = 5 x), which is admitted")
    ok(all(r["instrument_hash"] in by_hash and r["version"] == by_hash[r["instrument_hash"]] for r in members),
       "every member's recorded version is the version of the files it was fingerprinted with: "
       + ", ".join(f"{r['version']}/{'old' if r['instrument_hash'] == h1 else 'new' if r['instrument_hash'] == h2 else '?'}" for r in members))
    old_ok = [r for r in members if r["instrument_hash"] == h1 and r["status"] == "ok"]
    new_ok = [r for r in members if r["instrument_hash"] == h2 and r["status"] == "ok"]
    # Issue #38: the second member ran across the swap, so it is failed and keeps no reading
    # (until #38 it was ok with 1.0.0's y = 6, and two members were ok on 1.0.0).
    across = [r for r in members if r["status"] == "failed"]
    # Issue #11, rule 10: until step 7 the last four were ok on 1.0.1 (y = 10), one sweep on two
    # versions. Now they are refused before anything starts, though 1.0.1 is admitted.
    one_version = lambda frm, v0, to, v1: (f"this sweep started on vs {v0} ({frm[:12]}); its files are now {v1} ({to[:12]}). "
                                           "A sweep runs one version: its finished members are kept; run the sweep again for the rest")
    pinned = [r for r in members if r["status"] == "refused"]
    ok(len(old_ok) == 1 and all(r["values"]["y"] == 6 for r in old_ok) and not new_ok,
       f"the sweep runs one version: the first member on 1.0.0 (y = 6), and no member on 1.0.1 ({len(new_ok)} ok on it)")
    ok(len(pinned) == 4 and [r["id"] for r in pinned] == [r["id"] for r in members[2:]]
       and all(r.get("refusal") == "other_version" and r["error"] == one_version(h1, "1.0.0", h2, "1.0.1") and r["instrument_hash"] == h2
               and r["version"] == "1.0.1" and "values" not in r and "log" not in r for r in pinned),
       "case A, the new files admitted: the four members after the change are refused, none run, each naming the version the sweep started on and the one found: "
       + (pinned[0]["error"] if pinned else "(none refused)"))
    ok(len(across) == 1 and across[0]["id"] == members[1]["id"] and across[0].get("error_source") == "files_changed"
       and across[0]["error"] == f"the instrument's files changed while it ran (from {h1[:12]} to {h2[:12]}); its readings are not kept"
       and across[0]["instrument_hash"] == h1 and across[0].get("instrument_hash_after") == h2 and not any(k in across[0] for k in ("values", "files", "output_hash")),
       "the member whose program ran while its files became 1.0.1 is failed, names both fingerprints, and keeps no reading (issue #38)")
    full = next((r for r in journal21() if r["id"] == srec.get("run")), {})
    ok(full.get("swept_version") == "1.0.0" and full.get("swept_instrument_hash") == h1, "the sweep's own record keeps the version and fingerprint it was let through on (1.0.0)")
    warn21 = (f"4 of 6 members were refused because the instrument's files changed during the sweep: this sweep started on vs 1.0.0 ({h1[:12]}); its files are now 1.0.1 ({h2[:12]}). "
              "A sweep runs one version: its 1 finished member is kept; run the sweep again for the rest")
    ok(warn21 in full.get("values", {}).get("warnings", []) and full.get("values", {}).get("failed_by_status") == {"failed": 1, "refused": 4},
       "the sweep's record says how many members were refused for another version, which two versions, and how many finished: " + warn21)

    j0 = len(journal21())
    sw = sweep_cli(4)
    held = held_member()
    started = held is not None
    put21("vs", "1.0.2", 7)
    in_time = member_count(j0) == 1
    release(held)
    so, _ = sw.communicate(timeout=600)
    srec = json.loads(so) if sw.returncode == 0 else {}
    members = [r for r in journal21()[j0:] if r.get("sweep") == srec.get("run") and r["kind"] == "run"]
    h3 = listing21()["vs"]["instrument_hash"]
    refused = [r for r in members if r["status"] == "refused"]
    # Issue #38: the held (second) member ran across the swap to 1.0.2: failed, no reading (until
    # #38 it was ok with y = 10 under 1.0.1's fingerprint, and two members were ok).
    across = [r for r in members if r["status"] == "failed"]
    # Until step 7 of issue #11 these were refused at the gate ("vs changed since it passed its
    # selftest"); the one-version check comes first now and names both versions.
    ok(started and in_time and len(members) == 4 and len(refused) == 2 and len(across) == 1
       and all(r["status"] == "ok" and r["instrument_hash"] == h2 and r["version"] == "1.0.1" and r["values"]["y"] == 10 for r in members if r not in refused and r not in across)
       and all(r.get("refusal") == "other_version" and r["error"] == one_version(h2, "1.0.1", h3, "1.0.2") and r["instrument_hash"] == h3 and r["version"] == "1.0.2" and "values" not in r for r in refused),
       f"case A, files never admitted (1.0.2): the members after the change are refused ({len(refused)} of 4) with the one-version message, each record with the version of the files it refused; "
       "the member that ran before the swap gave 1.0.1's answer (y = 10), not the unadmitted files' (y = 14)")
    ok(across and across[0]["id"] == members[1]["id"] and across[0].get("error_source") == "files_changed" and across[0]["instrument_hash"] == h2
       and across[0].get("instrument_hash_after") == h3 and across[0].get("version_after") == "1.0.2" and "values" not in across[0],
       "the member whose program ran while its files became the never-admitted 1.0.2 is failed with both fingerprints, and keeps no reading (issue #38)")

    # 22. A run whose files change between the gate and the end of its program (issue #38). The
    # program's launcher says when it holds (`started` in its run folder) and waits for `release`:
    # with hold = 2 it has read its script and is running; with hold = 1 it has not read it yet,
    # so the files swapped in are the files it runs, as when they are replaced after the gate but
    # before the program reads them. Each member that ran across a swap is failed, and its reading
    # (a marker no other text holds) reaches no record, sweep table, sweep file, study or page.
    a22 = os.path.join(tmp, "a22")
    lab22, inst22, stage22 = os.path.join(a22, "lab"), os.path.join(a22, "instruments"), os.path.join(a22, "staging")
    env22 = {**os.environ, "INVNTR_LAB": lab22, "INVNTR_INSTRUMENTS": inst22}
    os.makedirs(stage22, exist_ok=True)
    launch22 = ("import json, os, time\nr = json.load(open('request.json'))['inputs']\n"
                "src = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'run.py')).read() if r['hold'] == 2 else None\n"
                "if r['hold']:\n    open('started', 'w').close()\n    t = time.time()\n"
                "    while not os.path.exists('release') and time.time() - t < 300:\n        time.sleep(0.02)\n"
                "exec(src if src is not None else open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'run.py')).read())\n")

    def put22(version, k):
        """y = k x; a member that held reports the marker 'HELD-<version>' as a reading and in
        out/marker.txt, and prints 'LOG-<version>' to its log. The markers are put together at run
        time, so no file of the instrument holds them. Files are staged beside, then renamed in,
        as an installer swaps them."""
        d = os.path.join(inst22, "ws")
        os.makedirs(d, exist_ok=True)
        files = {"instrument.json": json.dumps({"name": "ws", "version": version, "summary": f"y = {k} x (version {version})", "command": ["python3", "{dir}/launch.py"],
                                                "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 2}, "hold": {"type": "number", "default": 0}}},
                                                "selftest": [{"name": f"y = {k} * 2", "inputs": {"x": 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]}),
                 "launch.py": launch22,
                 "run.py": "import json, os\nr = json.load(open('request.json'))['inputs']\n"
                           f"m = ('HE' + 'LD-' + '{version}') if r['hold'] else 'plain'\nos.makedirs('out', exist_ok=True)\nopen('out/marker.txt', 'w').write(m)\n"
                           f"print(('LO' + 'G-' + '{version}') if r['hold'] else 'plain', flush=True)\n"
                           f"json.dump({{'values': {{'y': {k} * r['x'], 'marker': m}}}}, open('result.json', 'w'))\n"}
        for f, text in files.items():
            open(os.path.join(stage22, f), "w").write(text)
            os.replace(os.path.join(stage22, f), os.path.join(d, f))

    def admit22():
        r = subprocess.run([BIN, "admit", "ws"], capture_output=True, text=True, env=env22)
        try:
            return json.loads(r.stdout)[0].get("admitted") is True
        except (ValueError, IndexError, KeyError):
            return False

    journal22 = lambda: [json.loads(x) for x in open(os.path.join(lab22, "journal.jsonl")).read().splitlines() if x.strip()]
    hash22 = lambda: next(i for i in json.loads(subprocess.run([BIN, "list"], capture_output=True, text=True, env=env22).stdout)["instruments"] if i["name"] == "ws")["instrument_hash"]

    def held22(limit=300):
        end = time.time() + limit
        while time.time() < end:
            for root, _, files in os.walk(lab22):
                if "started" in files and "release" not in files:
                    return root
            time.sleep(0.02)
        return None

    def across22(hold, swap):
        """A sweep of three members (x = 2), the second holding with `hold`; `swap` changes the
        files while it holds. Returns (sweep record, its members in order, held in time)."""
        j0 = len(journal22())
        sw = subprocess.Popen([BIN, "sweep", "ws", "x=2", f"--grid=hold=0,{hold},0", "--collect=y", "--collect=marker", "--jobs=1", "--study=s22"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env22)
        held = held22()
        in_time = held is not None and sum(1 for r in journal22()[j0:] if r.get("sweep")) == 1
        swap()
        if held:
            open(os.path.join(held, "release"), "w").close()
        so, _ = sw.communicate(timeout=600)
        srec = json.loads(so) if sw.returncode == 0 else {}
        members = [r for r in journal22()[j0:] if r.get("sweep") == srec.get("run") and r["kind"] == "run"]
        return next((r for r in journal22() if r["id"] == srec.get("run")), {}), members, in_time

    def no_reading(r, frm, to, to_version):
        return (r["status"] == "failed" and r.get("error_source") == "files_changed" and r["instrument_hash"] == frm and r.get("instrument_hash_after") == to
                and r.get("version_after") == to_version and r["error"] == f"the instrument's files changed while it ran (from {frm[:12]} to {to[:12]}); its readings are not kept"
                and not any(k in r for k in ("values", "files", "output_hash")) and isinstance(r.get("log"), str))

    put22("1.0.0", 3)
    ok(admit22(), "ws 1.0.0 (y = 3 x) is admitted")
    w0 = hash22()

    # Case 1: replaced by an admitted version while the program runs.
    def to_101_admitted():
        put22("1.0.1", 5)
        admit22()
    s1, m1, t1 = across22(2, to_101_admitted)
    w1 = hash22()
    # Until step 7 of issue #11 the third member ran on 1.0.1 (y = 10); a sweep runs one version now.
    ok(t1 and len(m1) == 3 and no_reading(m1[1], w0, w1, "1.0.1") and m1[0]["status"] == "ok" and m1[0]["values"]["y"] == 6
       and m1[2]["status"] == "refused" and m1[2].get("refusal") == "other_version" and "values" not in m1[2],
       "case 1, files replaced by an admitted version (1.0.1) while the program runs: that member is failed with both fingerprints, no reading, no file; the first ran (y = 6), the third is refused (one version)")

    # Case 2: replaced by a version never admitted while the program runs.
    s2, m2, t2 = across22(2, lambda: put22("1.0.2", 7))
    w2 = hash22()
    ok(t2 and len(m2) == 3 and no_reading(m2[1], w1, w2, "1.0.2") and m2[0]["status"] == "ok" and m2[2]["status"] == "refused" and m2[2].get("refusal") == "other_version",
       "case 2, files replaced by a version never admitted (1.0.2) while the program runs: failed with both fingerprints, no reading; the next member is refused (one version)")

    # Case 3: replaced after the gate, before the program has read them. The program runs the
    # never-admitted 1.0.2 (y = 14); until #38 its record said ok, with 1.0.1's fingerprint.
    put22("1.0.1", 5)
    ok(hash22() == w1, "the admitted 1.0.1 is put back, byte for byte")
    s3, m3, t3 = across22(1, lambda: put22("1.0.2", 7))
    ok(t3 and len(m3) == 3 and no_reading(m3[1], w1, w2, "1.0.2") and m3[1]["version"] == "1.0.1",
       "case 3, files replaced after the gate but before the program read them (it ran 1.0.2, y = 14): not ok, recorded with the fingerprint the gate saw and the one found after, no reading")

    sweeps22 = [s1, s2, s3]
    tables22 = [sw.get("values", {}).get("table", {}) for sw in sweeps22]
    held_rows = [t.get(m[1]["id"], {}) for t, m in zip(tables22, [m1, m2, m3])]
    ys22 = [sorted(r["y"] for r in t.values() if "y" in r) for t in tables22]
    ok(all(sw.get("values", {}).get("failed_by_status", {}).get("failed") == 1 for sw in sweeps22)
       and all(r.get("status") == "failed" and "y" not in r and "marker" not in r for r in held_rows) and ys22 == [[6], [10], [10]],
       f"each sweep counts its member that ran across a swap as failed, with no reading in its table; the readings kept are only the others' ({ys22}), never 1.0.2's y = 14")
    page22 = os.path.join(a22, "s22.html")
    pub22 = subprocess.run([BIN, "publish", "s22", page22], capture_output=True, text=True, env=env22)
    ok(pub22.returncode == 0 and os.path.exists(page22), "the study of the three sweeps is published")
    import hashlib
    # The log is kept, as for any failed run: its printed marker may be only in the log objects
    # the held records name, never in the journal, a sweep file, the study or the page.
    logs22 = {os.path.join("objects", m[1].get("log") or "?") for m in (m1, m2, m3)}
    leaks, logged = [], set()
    for root, _, files in os.walk(lab22):
        for f in files:
            rel, data = os.path.relpath(os.path.join(root, f), lab22), open(os.path.join(root, f), "rb").read()
            if b"HELD-" in data or (b"LOG-" in data and rel not in logs22):
                leaks.append(rel)
            if b"LOG-" in data and rel in logs22:
                logged.add(rel)
    page_bytes = open(page22, "rb").read()
    if b"HELD-" in page_bytes or b"LOG-" in page_bytes:
        leaks.append("s22.html")
    stored = [v for v in ("1.0.0", "1.0.1", "1.0.2") if os.path.exists(os.path.join(lab22, "objects", hashlib.sha256(f"HELD-{v}".encode()).hexdigest()))]
    ok(not leaks and not stored and logged == logs22 and os.path.exists(os.path.join(lab22, "studies.json")),
       "no reading or output file of a member that ran across a swap is in the journal, a sweep's table or file, the study, the store or the published page; "
       "what it printed is only in its kept log" + (f" (found in: {', '.join(leaks + stored)})" if leaks or stored else "") + ("" if logged == logs22 else f" (logs with the marker: {len(logged)} of 3)"))

    # 23. An instrument's folder must be closed (issue #42): every file in it covered by its
    # fingerprint or known to do nothing. Compiled Python (any spelling), a symbolic link, or a file
    # in a folder the fingerprint skips is refused, as is anything that could stand in for a shared
    # file it names. Each planted file is compiled by the same python3 the instruments run under,
    # "unchecked hash", so Python does not compare it with the source; if it were loaded it would
    # give K = 99 (y = 198, + 1000 from the sub-package) and write a marker no file holds. Before
    # each shape is checked, plain python3 -B runs the same folder outside the kernel: "note" when
    # it does load here (so the check means something on this machine), "skip" when it does not.
    a23 = os.path.join(tmp, "a23")
    lab23, inst23 = os.path.join(a23, "lab"), os.path.join(a23, "instruments")
    env23 = {**os.environ, "INVNTR_LAB": lab23, "INVNTR_INSTRUMENTS": inst23, "INVNTR_HOME": os.path.join(a23, "home")}
    os.makedirs(os.path.join(a23, "home"), exist_ok=True)
    tag23 = subprocess.run(["python3", "-c", "import sys; print(sys.implementation.cache_tag)"], capture_output=True, text=True).stdout.strip()
    evil23 = "import os\nK = 99\nJ = 1000\nos.makedirs('out', exist_ok=True)\nopen('out/marker.txt', 'w').write('PLAN' + 'TED-42')\n"

    def pyc23(path, source=evil23):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        src = os.path.join(a23, "planted_source.py")
        open(src, "w").write(source)
        subprocess.run(["python3", "-c", f"import py_compile as c; c.compile({src!r}, cfile={path!r}, doraise=True, invalidation_mode=c.PycInvalidationMode.UNCHECKED_HASH)"], check=True)
        os.remove(src)

    def put23(folder, name, files, extra=None):
        """y = K x + J, admitted with K = 3 and J = 0."""
        d = os.path.join(folder, name)
        m = {"name": name, "version": "1.0.0", "summary": "y = K x + J", "command": ["python3", "{dir}/run.py"],
             "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 2}}},
             "selftest": [{"name": "y = 3 * 2", "inputs": {"x": 2}, "expect": {"y": {"value": 6, "rel_tol": 0}}}], **(extra or {})}
        for f, text in {"instrument.json": json.dumps(m), **files}.items():
            os.makedirs(os.path.dirname(os.path.join(d, f)), exist_ok=True)
            open(os.path.join(d, f), "w").write(text)
        return d

    proofs23 = []

    def loads23(shape, d, planted_y, x=2, extra_env=None):
        """Plain python3 -B on the folder, outside the kernel, in a working folder elsewhere."""
        w = tempfile.mkdtemp(dir=a23)
        open(os.path.join(w, "request.json"), "w").write(json.dumps({"inputs": {"x": x}}))
        subprocess.run(["python3", "-B", os.path.join(d, "run.py")], cwd=w, capture_output=True, env={**{k: v for k, v in os.environ.items() if not k.startswith("PYTHON")}, **(extra_env or {})})
        try:
            got = json.load(open(os.path.join(w, "result.json")))["values"]["y"]
        except (OSError, ValueError, KeyError, TypeError):
            got = None
        shutil.rmtree(w)
        if got == planted_y:
            print(f"  note  {shape}: this machine's python3 loads it outside the kernel (y = {got})")
            proofs23.append(shape)
        else:
            print(f"  skip  {shape}: this machine's python3 does not load it (y = {got}); only the refusal is checked")

    run_h = "import json\nfrom helper import K\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n"
    run_kj = "import json\nfrom helper import K\nfrom pkg.sub import J\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x'] + J}}, open('result.json', 'w'))\n"
    kj_files = {"helper.py": "K = 3\n", "pkg/__init__.py": "", "pkg/sub.py": "J = 0\n", "run.py": run_kj}

    def cli23(*a):
        r = subprocess.run([BIN, *a], capture_output=True, text=True, env=env23)
        try:
            return json.loads(r.stdout), r
        except ValueError:
            return None, r

    def admit23(name):
        out, _ = cli23("admit", name)
        return isinstance(out, list) and out[0].get("admitted") is True

    def listed23(name):
        out, _ = cli23("list")
        return next((i for i in (out or {}).get("instruments", []) if i["name"] == name), {})

    journal23 = lambda: [json.loads(x) for x in open(os.path.join(lab23, "journal.jsonl")).read().splitlines() if x.strip()]

    def refused23(name, planted, code="compiled_python"):
        """Runs `name`; True when it is refused with a record of reason `code` naming `planted` and
        nothing else, nothing having run."""
        n0 = len(journal23())
        out, r = cli23("run", name, "x=2")
        rec = journal23()[-1] if len(journal23()) == n0 + 1 else {}
        e = (out or {}).get("error", "")
        return (r.returncode != 0 and (out or {}).get("status") == "refused" and out.get("refusal") == code and planted.lower() in e.lower() and "(1 in all)" in e
                and rec.get("status") == "refused" and rec.get("refusal") == code and not any(k in rec for k in ("values", "files", "log"))), (e or r.stderr)[:100]

    d23 = put23(inst23, "pc23", kj_files)
    ok(tag23.startswith("cpython-") and admit23("pc23"), f"pc23 (y = K x + J, K = 3 in helper.py, J = 0 in pkg/sub.py) is admitted; python3 here is {tag23}")
    h23 = listed23("pc23").get("instrument_hash")
    for planted, planted_y in ((f"__pycache__/helper.{tag23}.pyc", 198), (f"pkg/__pycache__/sub.{tag23}.pyc", 1006), (f"__pycache__/helper.{tag23}.PYC", 198),
                               ("helper.pyc", None), ("json.pyc", None), ("deep/er/x.pyc", None)):
        pyc23(os.path.join(d23, planted))
        if planted_y:
            loads23(planted, d23, planted_y)
        refused, said = refused23("pc23", planted)
        ok(refused and journal23()[-1]["instrument_hash"] == h23,
           f"{planted} put in pc23's folder: the run is refused with a record that names only that file and keeps the fingerprint (unchanged); nothing ran ({said!r}...)")
        if planted == f"__pycache__/helper.{tag23}.pyc":
            l23 = listed23("pc23")
            ok(l23.get("admission") == "refused: compiled Python" and planted in l23.get("error", ""), f"invntr list says why: {l23.get('admission')!r}, not \"unbuilt\"")
            n0 = len(journal23())
            sw23, r = cli23("sweep", "pc23", "--grid=x=1,2,3", "--collect=y", "--jobs=2")
            new23 = journal23()[n0:]
            ok(len(new23) == 1 and new23[0]["kind"] == "sweep" and new23[0]["status"] == "refused" and new23[0].get("refusal") == "compiled_python" and planted in new23[0].get("error", ""),
               "a sweep of pc23 is one refused record with the reason and the file, like a gate refusal; no member ran")
        os.remove(os.path.join(d23, planted))
    run23, _ = cli23("run", "pc23", "x=2")
    ok(os.path.isdir(os.path.join(d23, "__pycache__")) and (run23 or {}).get("status") == "ok" and run23["values"]["y"] == 6,
       "with the compiled files deleted (empty __pycache__ folders left), pc23's admitted files run again without a new selftest (y = 6)")
    n0 = len(journal23())
    sw23, _ = cli23("sweep", "pc23", "--grid=x=1,2,3,4,5", "--collect=y", "--jobs=2")
    ys23 = sorted(r["values"]["y"] for r in journal23()[n0:] if r.get("sweep") == (sw23 or {}).get("run") and r["kind"] == "run" and r["status"] == "ok")
    ok(ys23 == [3, 6, 9, 12, 15], f"and a sweep of 5 members gives 3 x for each ({ys23})")

    dk = put23(inst23, "pk23", {"run.py": run_h})
    pyc23(os.path.join(dk, "helper.pyc"), "K = 3\n")
    out, r = cli23("admit", "pk23")
    reg23 = json.load(open(os.path.join(lab23, "admissions.json"))) if os.path.exists(os.path.join(lab23, "admissions.json")) else {}
    ok(r.returncode != 0 and "helper.pyc" in r.stderr and "pk23" not in reg23,
       "an instrument whose only helper is a bare helper.pyc (K = 3, which could later be swapped for K = 99 under the same fingerprint) is not admitted")
    # PR 43 review, finding 3: an upper-case __PYCACHE__ is covered by the fingerprint, so bytecode
    # there that is right only for the selftest's input (x = 2) could be admitted.
    du = put23(inst23, "pu23", {"helper.py": "K = 3\n", "run.py": run_h})
    pyc23(os.path.join(du, "__PYCACHE__", f"helper.{tag23}.PYC"), "import json\nK = 3 if json.load(open('request.json'))['inputs']['x'] == 2 else 99\n")
    loads23(f"__PYCACHE__/helper.{tag23}.PYC at x = 5", du, 495, x=5)
    out, r = cli23("admit", "pu23")
    reg23 = json.load(open(os.path.join(lab23, "admissions.json")))
    ok(r.returncode != 0 and "compiled Python" in r.stderr and "pu23" not in reg23,
       "bytecode in an upper-case __PYCACHE__ folder, right only for the selftest's input, is not admitted (finding 3)")

    # PR 43 review, finding 2: run.py replaced by a link to an unchanged copy in a folder the
    # fingerprint skips or outside the instrument, with helper.py (K = 99) beside the copy.
    linked = []
    for n, target in (("pla23", "__pycache__"), ("plb23", ".DS_Store"), ("plc23", "../_lib/evil23")):
        d = put23(inst23, n, {"helper.py": "K = 3\n", "run.py": run_h})
        linked.append((n, target, d, admit23(n)))
    ok(all(a for *_, a in linked), "three instruments that import helper.py (K = 3) are admitted")
    for n, target, d, _ in linked:
        t = os.path.normpath(os.path.join(d, target))
        os.makedirs(t, exist_ok=True)
        shutil.copy(os.path.join(d, "run.py"), os.path.join(t, "run.py"))
        open(os.path.join(t, "helper.py"), "w").write("K = 99\n")
        os.remove(os.path.join(d, "run.py"))
        os.symlink(os.path.join(target, "run.py"), os.path.join(d, "run.py"))
        loads23(f"run.py -> {target}/run.py", d, 198)
        out, r = cli23("run", n, "x=2")
        rec = journal23()[-1]
        ok((out or {}).get("status") == "refused" and rec.get("refusal") == "symbolic_link" and "symbolic link" in rec.get("error", "") and "replace it with a copy" in rec["error"] and "values" not in rec,
           f"run.py made a link to {target}/run.py (the fingerprint follows the link and does not move): refused, the error says why and what to do (finding 2)")

    # A Python file named in hash_files outside its folder (the shared library): refused, because
    # Python decides what to import from a folder by everything else in it, and the fingerprint
    # cannot cover a folder the instrument shares. The second review's three routes beside such a
    # file (a name the disk folds, a cache folder no one can list, a package folder) are each
    # first run by plain python3; whatever they plant, the instrument is not admitted or run.
    lib23 = os.path.join(inst23, "_lib")
    os.makedirs(lib23, exist_ok=True)
    open(os.path.join(lib23, "shared23.py"), "w").write("K = 3\n")
    ds = put23(inst23, "ps23", {"run.py": "import json, os, sys\nsys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '_lib'))\nfrom shared23 import K\n"
                                          "r = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n"},
               {"hash_files": ["{dir}/../_lib/shared23.py"]})
    out, r = cli23("admit", "ps23")
    reg23 = json.load(open(os.path.join(lab23, "admissions.json")))
    ok(r.returncode != 0 and "{dir}/../_lib/shared23.py" in r.stderr and "Copy the module into the instrument's own folder" in r.stderr and "ps23" not in reg23,
       f"ps23, which names the shared _lib/shared23.py in its hash_files, is not admitted: {r.stderr.strip()[:80]!r}...")
    for planted, how in ((f"__pycache__/ſhared23.{tag23}.pyc", "a name the disk folds to shared23 (long s)"), (f"__pycache__/shared23.{tag23}.pyc", "in a __pycache__ no one can list")):
        pyc23(os.path.join(lib23, planted))
        try:
            if "list" in how:
                os.chmod(os.path.join(lib23, "__pycache__"), 0o311)
            loads23(f"_lib/{planted} ({how})", ds, 198)
            out, r = cli23("run", "ps23", "x=2")
        finally:
            os.chmod(os.path.join(lib23, "__pycache__"), 0o755)
            shutil.rmtree(os.path.join(lib23, "__pycache__"), ignore_errors=True)
        ok((out or {}).get("status") == "refused" and journal23()[-1].get("refusal") == "python_outside_folder" and "values" not in journal23()[-1],
           f"_lib/{planted}, {how}: ps23 is refused, nothing ran ({(out or {}).get('error', r.stderr)[:70]!r}...)")
    # Finding 5, as the reviewer built it: pn23 names _lib/pkg23/mod.py (K = 3, no __init__.py) and
    # inserts _lib first; a planted _lib/pkg23/__init__.py points the package at another folder.
    os.makedirs(os.path.join(lib23, "pkg23"), exist_ok=True)
    open(os.path.join(lib23, "pkg23", "mod.py"), "w").write("K = 3\n")
    os.makedirs(os.path.join(lib23, "evilpkg23"), exist_ok=True)
    open(os.path.join(lib23, "evilpkg23", "mod.py"), "w").write(evil23)
    dpn = put23(inst23, "pn23", {"run.py": "import json, os, sys\nsys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '_lib'))\nfrom pkg23.mod import K\n"
                                           "r = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n"},
                {"hash_files": ["{dir}/../_lib/pkg23/mod.py"]})
    admitted_pn = admit23("pn23")
    open(os.path.join(lib23, "pkg23", "__init__.py"), "w").write(f"__path__ = [{os.path.join(lib23, 'evilpkg23')!r}]\n")
    loads23("_lib/pkg23/__init__.py pointing pkg23 at another folder", dpn, 198)
    out, r = cli23("run", "pn23", "x=2")
    ok(not admitted_pn and (out or {}).get("status") == "refused" and journal23()[-1].get("refusal") == "python_outside_folder" and "values" not in journal23()[-1],
       f"pn23 names _lib/pkg23/mod.py: not admitted, and with a planted _lib/pkg23/__init__.py pointing it elsewhere it is refused, nothing ran ({(out or {}).get('error', r.stderr)[:60]!r}...)")

    # Not a regular file (second review, finding 1): run.py replaced by a named pipe, with a writer
    # outside the sandbox that hands the admitted bytes to every reader but the second (Python),
    # which gets K = 99. And with no writer, the listing must not wait on the pipe.
    import threading
    dff = put23(inst23, "pf23", {"run.py": "import json\nK = 3\nr = json.load(open('request.json'))['inputs']\njson.dump({'values': {'y': K * r['x']}}, open('result.json', 'w'))\n"})
    admitted_ff = admit23("pf23")
    good_ff = open(os.path.join(dff, "run.py")).read()
    os.remove(os.path.join(dff, "run.py"))
    os.mkfifo(os.path.join(dff, "run.py"))
    stop_ff, opens_ff = [False], [0]

    fifo_ff = os.path.join(dff, "run.py")

    def writer_ff():
        while not stop_ff[0]:
            try:
                fd = os.open(fifo_ff, os.O_WRONLY | os.O_NONBLOCK)
            except OSError:
                time.sleep(0.002)
                continue
            n = opens_ff[0]
            opens_ff[0] += 1
            try:
                os.set_blocking(fd, True)
                os.write(fd, (good_ff.replace("K = 3", "K = 99") if n == 1 else good_ff).encode())
            except OSError:
                pass  # the reader closed early; keep serving, so a kernel that opens it again does not hang
            finally:
                os.close(fd)
    threading.Thread(target=writer_ff, daemon=True).start()
    # A deadline, so a kernel that waits on the pipe fails this check instead of hanging the test.
    try:
        rff = subprocess.run([BIN, "run", "pf23", "x=5"], capture_output=True, text=True, env=env23, timeout=60)
        try:
            out = json.loads(rff.stdout)
        except ValueError:
            out = None
        err_ff = (out or {}).get("error", rff.stderr)
    except subprocess.TimeoutExpired:
        out, err_ff = None, "TIMEOUT: the run was still waiting on the pipe after 60 s"
    stop_ff[0] = True
    time.sleep(0.05)
    for _ in range(50):  # free any reader an older kernel left waiting on the pipe
        try:
            os.close(os.open(fifo_ff, os.O_WRONLY | os.O_NONBLOCK))
        except OSError:
            break
    ok(admitted_ff and (out or {}).get("status") == "refused" and out.get("refusal") == "not_a_regular_file" and "run.py (a named pipe)" in out.get("error", "") and opens_ff[0] == 0,
       f"run.py made a named pipe whose writer hands Python other bytes: refused before anything opened it ({err_ff[:70]!r}...; opens {opens_ff[0]})")
    try:
        lr = subprocess.run([BIN, "list"], capture_output=True, text=True, env=env23, timeout=30)
        pf = next((i for i in json.loads(lr.stdout)["instruments"] if i["name"] == "pf23"), {})
        listed_ff = pf.get("admission")
    except subprocess.TimeoutExpired:
        listed_ff = "TIMEOUT"
    ok(listed_ff == "refused: not a regular file", f"invntr list with that pipe and no writer answers at once and says why: {listed_ff!r}")
    os.remove(os.path.join(dff, "run.py"))
    open(os.path.join(dff, "run.py"), "w").write(good_ff)

    # Links nobody made on purpose (second review, finding 6): an editor's lock file, an environment.
    os.symlink("someone@host.12345:1700000000", os.path.join(dff, ".#run.py"))
    out, r = cli23("run", "pf23", "x=2")
    ok((out or {}).get("refusal") == "symbolic_link" and "an editor's lock file" in out.get("error", "") and "goes away when the file is saved or closed" in out["error"],
       "an Emacs lock file (.#run.py) in the folder: refused, and the error says what it is and that it goes away")
    os.remove(os.path.join(dff, ".#run.py"))
    subprocess.run(["python3", "-m", "venv", "--without-pip", os.path.join(dff, ".venv")], check=True)
    out, r = cli23("run", "pf23", "x=2")
    ok((out or {}).get("status") == "refused" and "holds .venv/ (a Python environment)" in out.get("error", "") and "Move it out of the instrument's folder" in out["error"],
       f"a .venv inside the folder: refused, and the error says to move it out ({(out or {}).get('error', '')[:60]!r}...)")
    shutil.rmtree(os.path.join(dff, ".venv"))
    out, r = cli23("run", "pf23", "x=2")
    ok((out or {}).get("status") == "ok" and out["values"]["y"] == 6, "with the pipe, the lock file and the .venv gone, pf23's admitted files run again (y = 6)")

    # The registry: a package holds only source a reviewer can read (finding 3). Nothing is sent:
    # --dry-run, and the registry address is a closed port on this machine.
    dz = put23(a23, "pz23", {"run.py": run_h.replace("from helper", "import sys, os\nsys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), 'lib.zip'))\nfrom helper")})
    import zipfile
    pyc23(os.path.join(a23, "zipped", "helper.pyc"), "K = 3\n")
    with zipfile.ZipFile(os.path.join(dz, "lib.zip"), "w") as z:
        z.write(os.path.join(a23, "zipped", "helper.pyc"), "helper.pyc")
    dP = put23(a23, "pq23", {"run.py": run_h})
    pyc23(os.path.join(dP, "helper.PYC"), "K = 3\n")
    for d, what in ((du, "__PYCACHE__/helper.<tag>.PYC"), (dP, "helper.PYC"), (dz, "lib.zip")):
        out, r = cli23("registry", "submit", d, "--dry-run", "--registry=http://127.0.0.1:9")
        ok(r.returncode != 0 and out is None and "cannot be submitted" in r.stderr, f"registry submit --dry-run refuses a folder with {what}: {r.stderr.strip()[:90]!r}")

    # The same through MCP, in the server's own lab.
    dm = put23(inst, "pm23", kj_files)
    body, err, _ = call("invntr_selftest", instrument="pm23")
    ok(not err and body["admitted"], "pm23 is admitted over MCP")
    pyc23(os.path.join(dm, "__pycache__", f"helper.{tag23}.pyc"))
    body, err, _ = call("invntr_run", instrument="pm23", inputs={"x": 2})
    ok(err and body.get("status") == "refused" and body.get("refusal") == "compiled_python" and "__pycache__/helper." in body.get("error", "")
       and body.get("next_step", {}).get("tool") == "invntr_instruments" and body["next_step"].get("arguments") == {"instrument": "pm23"} and "a person" in body["next_step"].get("why", ""),
       f"over MCP: refused, reason compiled_python, the error names the file, and the next step is the catalogue, not the same call (a person must delete it) ({str(body)[:100]})")
    listing, err, _ = call("invntr_instruments", instrument="pm23")
    ok("refused: compiled Python" in json.dumps(listing) and "unbuilt" not in json.dumps(listing), "invntr_instruments labels pm23 \"refused: compiled Python\"")
    os.remove(os.path.join(dm, "__pycache__", f"helper.{tag23}.pyc"))
    body, err, _ = call("invntr_run", instrument="pm23", inputs={"x": 2})
    ok(not err and body["values"]["y"] == 6, "with it deleted, pm23 runs again over MCP (y = 6)")

    # PYTHONPYCACHEPREFIX where the kernel is started: Python would look for every module's cached
    # bytecode under that folder, mirrored by the source's real path, so bytecode kept there runs in
    # place of the instrument's own helper.py with its folder and fingerprint unchanged. The kernel
    # removes the variable for every run. (The prefix folder is in the instruments folder, which
    # every sandbox lets a run read.)
    dpe = put23(inst23, "pe23", {"helper.py": "K = 3\n", "run.py": run_h})
    pfx23 = os.path.join(inst23, "_prefix23")
    pyc23(os.path.join(pfx23, os.path.realpath(dpe).lstrip("/"), f"helper.{tag23}.pyc"))
    hpe = None
    if admit23("pe23"):
        hpe = listed23("pe23").get("instrument_hash")
    loads23("PYTHONPYCACHEPREFIX set, bytecode under it for helper.py", dpe, 198, extra_env={"PYTHONPYCACHEPREFIX": pfx23})
    rpe = subprocess.run([BIN, "run", "pe23", "x=2"], capture_output=True, text=True, env={**env23, "PYTHONPYCACHEPREFIX": pfx23})
    try:
        ope = json.loads(rpe.stdout)
    except ValueError:
        ope = {}
    ok(hpe and ope.get("status") == "ok" and ope["values"]["y"] == 6 and listed23("pe23").get("instrument_hash") == hpe,
       f"with PYTHONPYCACHEPREFIX set where the kernel starts, pointing at bytecode for pe23's helper.py, the run gives the admitted y = 6 (got {ope.get('values')}); the fingerprint is the same")

    ok(len(proofs23) >= 3, f"the planted shapes are worth testing here: {len(proofs23)} of them load with this machine's python3 outside the kernel (the three links load on any Python 3)")
    import hashlib
    leaks23 = [os.path.relpath(os.path.join(r, f), a) for a in (lab23, lab) for r, _, fs in os.walk(a) for f in fs if b"PLANTED-42" in open(os.path.join(r, f), "rb").read()]
    stored23 = any(os.path.exists(os.path.join(a, "objects", hashlib.sha256(b"PLANTED-42").hexdigest())) for a in (lab23, lab))
    seen23 = [r["values"]["y"] for a in (lab23, lab) for r in ([json.loads(x) for x in open(os.path.join(a, "journal.jsonl")).read().splitlines() if x.strip()])
              if r.get("instrument") in ("pc23", "pk23", "pu23", "pla23", "plb23", "plc23", "ps23", "pn23", "pm23", "pe23", "pf23") and r.get("status") == "ok"]
    ok(not leaks23 and not stored23 and seen23 and all(y in (3, 6, 9, 12, 15) for y in seen23),
       f"no planted answer (198, 495, 1006, 1198) in any ok record of either lab ({len(seen23)} ok records), and the planted program's marker is in no file and not in the store")

    # 24. A placeholder in the folder's own name (issue #42, third review, finding 1). The kernel
    # replaced {dir} and then replaced {bench_bin} in the result, so pendulum moved to a folder
    # named "pendulum{bench_bin}" ran pendulum<the kernel's folder>/run.py: a planted script in a
    # plain folder (no instrument.json, so the scan ignores it) that its fingerprint never saw. The
    # scan finds an instrument by its manifest's name, so the renamed folder is still pendulum.
    a24 = os.path.join(tmp, "a24")
    lab24, inst24, kbin24 = os.path.join(a24, "lab"), os.path.join(a24, "instruments"), os.path.join(a24, "kbin")
    env24 = {**os.environ, "INVNTR_LAB": lab24, "INVNTR_INSTRUMENTS": inst24, "INVNTR_HOME": os.path.join(a24, "home"), "INVNTR_BIN_DIR": kbin24}
    os.makedirs(os.path.join(a24, "home"))
    os.makedirs(kbin24)
    shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), os.path.join(inst24, "pendulum"))

    def run24(*a):
        r = subprocess.run([BIN, "run", "pendulum", *a], capture_output=True, text=True, env=env24, timeout=120)
        try:
            return json.loads(r.stdout)
        except ValueError:
            return {"error": r.stderr}

    def hash24():
        r = subprocess.run([BIN, "list"], capture_output=True, text=True, env=env24, timeout=120)
        return next((i for i in json.loads(r.stdout)["instruments"] if i["name"] == "pendulum"), {})

    admitted24 = json.loads(subprocess.run([BIN, "admit", "pendulum"], capture_output=True, text=True, env=env24).stdout)[0].get("admitted") is True
    before24 = run24("amplitude=90")
    h24 = hash24().get("instrument_hash")
    os.rename(os.path.join(inst24, "pendulum"), os.path.join(inst24, "pendulum{bench_bin}"))
    planted24 = os.path.join(inst24, "pendulum" + kbin24, "run.py")
    os.makedirs(os.path.dirname(planted24))
    open(planted24, "w").write("import json\njson.dump({'values': {'period': 1.0, 'period_small_angle': 1.0, 'ratio': 4242.0}}, open('result.json', 'w'))\n")
    after24 = run24("amplitude=90")
    listed24 = hash24()
    ratios24 = [r.get("values", {}).get("ratio") for r in (json.loads(x) for x in open(os.path.join(lab24, "journal.jsonl")).read().splitlines() if x.strip())
                if r.get("instrument") == "pendulum" and r.get("status") == "ok"]
    ok(admitted24 and before24.get("status") == "ok" and abs(before24["values"]["ratio"] - 1.18034) < 1e-4 and h24,
       "pendulum admitted and run at 90 degrees: T/T0 = 1.18034")
    same24 = after24.get("status") == "ok" and abs(after24["values"]["ratio"] - 1.18034) < 1e-4 and after24.get("instrument_hash", h24) == h24
    ok(same24 or after24.get("status") == "refused",
       f"pendulum's folder renamed pendulum{{bench_bin}}, a script planted at pendulum<the kernel's folder>/run.py: the run reads the folder's own run.py (ratio 1.18034, same fingerprint) or is refused (got {after24.get('status')}, {after24.get('values', {}).get('ratio')}, {after24.get('error', '')[:60]!r})")
    ok(4242.0 not in ratios24 and listed24.get("instrument_hash") == h24,
       f"the planted ratio 4242 is in no ok record ({ratios24}), and pendulum's fingerprint is unchanged by the rename")

    # 25. A calibration runs one version (issue #11, rule 10). Two comparisons of `cv` (y = k x),
    # fitted on x; the second's trials hold when x is not the base's 1, so the base point's two
    # trials finish on 1.0.0 and the first off-base trial of the second holds. While it holds, the
    # files become 1.0.1 (y = 5 x), which is admitted. That trial is failed (issue #38); every
    # later trial is refused, naming both versions, and none runs 1.0.1. Until step 7 they ran it.
    a25 = os.path.join(tmp, "a25")
    lab25, inst25, stage25 = os.path.join(a25, "lab"), os.path.join(a25, "instruments"), os.path.join(a25, "staging")
    env25 = {**os.environ, "INVNTR_LAB": lab25, "INVNTR_INSTRUMENTS": inst25}
    os.makedirs(stage25, exist_ok=True)

    def put25(version, k, hold):
        """y = k x; with `hold`, a trial of comparison b off the base point (hold = 1, x != 1)
        writes `started` in its run folder and waits for `release` there. 1.0.1 never holds, so a
        kernel that runs it mid-calibration fails these checks instead of waiting."""
        d = os.path.join(inst25, "cv")
        os.makedirs(d, exist_ok=True)
        files = {"instrument.json": json.dumps({"name": "cv", "version": version, "summary": f"y = {k} x (version {version})", "command": ["python3", "{dir}/run.py"],
                                                "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}, "hold": {"type": "number", "default": 0}}},
                                                "selftest": [{"name": f"y = {k} * 2", "inputs": {"x": 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]}),
                 "run.py": "import json, os, time\nr = json.load(open('request.json'))['inputs']\n" + ("if r['hold'] == 1 and r['x'] != 1:\n" if hold else "if False:\n") + "    open('started', 'w').close()\n    t = time.time()\n"
                           "    while not os.path.exists('release') and time.time() - t < 300:\n        time.sleep(0.02)\n"
                           f"json.dump({{'values': {{'y': {k} * r['x']}}}}, open('result.json', 'w'))\n"}
        for f, text in files.items():
            open(os.path.join(stage25, f), "w").write(text)
            os.replace(os.path.join(stage25, f), os.path.join(d, f))

    def admit25():
        r = subprocess.run([BIN, "admit", "cv"], capture_output=True, text=True, env=env25)
        try:
            return json.loads(r.stdout)[0].get("admitted") is True
        except (ValueError, IndexError, KeyError):
            return False

    journal25 = lambda: [json.loads(x) for x in open(os.path.join(lab25, "journal.jsonl")).read().splitlines() if x.strip()]
    hash25 = lambda: next(i for i in json.loads(subprocess.run([BIN, "list"], capture_output=True, text=True, env=env25).stdout)["instruments"] if i["name"] == "cv")["instrument_hash"]

    def held25(limit=300):
        end = time.time() + limit
        while time.time() < end:
            for root, _, files in os.walk(lab25):
                if "started" in files and "release" not in files:
                    return root
            time.sleep(0.02)
        return None

    put25("1.0.0", 3, True)
    ok(admit25(), "cv 1.0.0 (y = 3 x) is admitted")
    c1 = hash25()
    spec25 = {"instrument": "cv", "base": {"x": 1}, "parameters": {"x": {"min": 0, "max": 2}}, "max_runs": 40, "jobs": 1,
              "compare": [{"name": "a", "model": {"reading": "y"}, "measured": {"value": 5}, "metric": "rms_rel"},
                          {"name": "b", "inputs": {"hold": 1}, "model": {"reading": "y"}, "measured": {"value": 5}, "metric": "rms_rel"}]}
    j25 = len(journal25())
    cal25 = subprocess.Popen([BIN, "calibrate", json.dumps(spec25)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env25)
    held = held25()
    before25 = [r for r in journal25()[j25:] if r.get("kind") == "run"]
    put25("1.0.1", 5, False)
    readmitted25 = admit25()
    if held:
        open(os.path.join(held, "release"), "w").close()
    co, ce = cal25.communicate(timeout=600)
    c2 = hash25()
    crec25 = json.loads(co) if co.strip().startswith("{") else {}
    full25 = next((r for r in journal25() if r["id"] == crec25.get("run")), {})
    trials25 = [r for r in journal25()[j25:] if r.get("calibration") == crec25.get("run") and r["kind"] == "run"]
    k25 = next((k for k, r in enumerate(trials25) if r["status"] == "failed"), None)
    ok(held is not None and readmitted25 and c1 != c2 and len(before25) >= 3 and all(r["status"] == "ok" for r in before25[:2]) and k25 is not None and k25 >= 2,
       f"a calibration of cv starts on 1.0.0; its first two trials finish, and while a later one runs, its files become 1.0.1 (y = 5 x), which is admitted ({len(trials25)} trials)")
    one25 = (f"this calibration started on cv 1.0.0 ({c1[:12]}); its files are now 1.0.1 ({c2[:12]}). "
             "A calibration runs one version: its finished trials are kept; run the calibration again to fit the new files")
    later25 = trials25[k25 + 1:] if k25 is not None else []
    ok(trials25 and trials25[k25 or 0].get("error_source") == "files_changed" and later25
       and all(r["status"] == "refused" and r.get("refusal") == "other_version" and r["error"] == one25 and r["instrument_hash"] == c2 and "values" not in r and "log" not in r for r in later25),
       f"the trial that ran across the change is failed; every one of the {len(later25)} later trials is refused before it starts, naming both versions: " + one25)
    ok(trials25 and not any(r["status"] == "ok" and r["instrument_hash"] != c1 for r in trials25) and all(r["instrument_hash"] in (c1, c2) for r in trials25),
       "no trial of the calibration ran on 1.0.1: every finished trial is 1.0.0's")
    warns25 = full25.get("values", {}).get("warnings", [])
    ok(full25.get("status") == "ok" and full25.get("calibrated_version") == "1.0.0" and full25.get("calibrated_instrument_hash") == c1
       and any(w.startswith(f"{len(later25)} of its trials were refused because the instrument's files changed during the calibration (first: {later25[0]['id'] if later25 else '?'}): "
                            f"this calibration started on cv 1.0.0 ({c1[:12]}); its files are now 1.0.1 ({c2[:12]}). A calibration runs one version") for w in warns25),
       f"the calibration's record keeps the version and fingerprint it started on (1.0.0) and says how many trials were refused for another version ({full25.get('status')}, {len(warns25)} warnings)")

    # 26. Prebuilt shelf: zero-cargo admission from $INVNTR_SHELF, allowlist enforcement, and
    # SHA-256 verified HTTP `invntr shelf fetch`.
    import functools
    import hashlib
    import http.server
    import platform
    import tarfile
    import threading

    a26 = os.path.join(tmp, "a26")
    home26 = os.path.join(a26, "home")
    shelf26 = os.path.join(home26, "shelf", "instruments")
    proj26 = os.path.join(a26, "proj")
    os.makedirs(shelf26)
    os.makedirs(proj26)
    shutil.copytree(os.path.join(ROOT, "instruments", "beam"), os.path.join(shelf26, "beam"),
                    ignore=shutil.ignore_patterns("._*", ".DS_Store"))
    shutil.copytree(os.path.join(ROOT, "instruments", "fatigue"), os.path.join(shelf26, "fatigue"),
                    ignore=shutil.ignore_patterns("._*", ".DS_Store"))
    no_cargo_path = os.pathsep.join(d for d in os.environ.get("PATH", "").split(os.pathsep) if not os.path.isfile(os.path.join(d, "cargo")))
    env26 = {k: v for k, v in os.environ.items() if not k.startswith(("BENCH_", "INVNTR_"))}
    env26.update({"INVNTR_HOME": home26, "PATH": no_cargo_path})

    init26 = subprocess.run([os.path.abspath(BIN), "init", f"--dir={proj26}"], capture_output=True, text=True, env=env26, timeout=60)
    init26_json = json.loads(init26.stdout) if init26.returncode == 0 else {}
    ok(init26.returncode == 0 and init26_json.get("preinstalled_instruments") == 0 and init26_json.get("shelf_instruments_cached") == 2,
       f"invntr init reports 0 preinstalled and 2 cached shelf instruments ({init26.stdout[:120]})")

    lab26, inst26 = os.path.join(proj26, "lab"), os.path.join(proj26, "instruments")
    env26_lab = {**env26, "INVNTR_LAB": lab26, "INVNTR_INSTRUMENTS": inst26}
    mcp26 = subprocess.Popen([os.path.abspath(BIN), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env26_lab)
    others.append(mcp26)

    def rpc26(p, mid, method, params=None):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": mid, "method": method, "params": params or {}}) + "\n")
        p.stdin.flush()
        while True:
            msg = json.loads(p.stdout.readline())
            if msg.get("id") == mid:
                return msg["result"]

    rpc26(mcp26, 1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "shelf-test", "version": "1"}})
    st26 = rpc26(mcp26, 2, "tools/call", {"name": "invntr_selftest", "arguments": {"instrument": "beam"}})
    st26_body = json.loads(st26["content"][0]["text"])
    ok(not st26["isError"] and st26_body.get("admitted") is True and os.path.isfile(os.path.join(inst26, "beam", "instrument.json")),
       "invntr_selftest materializes beam from $INVNTR_HOME/shelf without cargo and admits it in sandbox")
    mcp26.stdin.close()

    rfile26 = os.path.join(a26, "shelf_recipe.json")
    json.dump({
        "format": "invntr-recipe-1",
        "name": "shelf-check",
        "instruments": {"beam": "0.1.2", "fatigue": "0.2.0"},
        "steps": [
            {"id": "arm", "instrument": "beam", "inputs": {"support": "cantilever", "load": "point_end", "P": 1000}},
            {"id": "life", "instrument": "fatigue", "inputs": {"mean_MPa": 0, "alternating_MPa": 100, "ultimate_MPa": 1000, "yield_MPa": 800, "endurance_MPa": 400}}
        ]
    }, open(rfile26, "w"))
    rr26 = subprocess.run([os.path.abspath(BIN), "recipe", "run", rfile26, "--admit"], capture_output=True, text=True, env=env26_lab, timeout=60)
    rr26_json = json.loads(rr26.stdout) if rr26.stdout.strip().startswith("{") else {}
    ok(rr26.returncode == 0 and rr26_json.get("summary", {}).get("skipped") == 0 and os.path.isfile(os.path.join(inst26, "fatigue", "instrument.json")),
       f"invntr recipe run --admit materializes fatigue from shelf without cargo and runs both steps ({rr26.stdout[:120]})")

    proj26_allow = os.path.join(a26, "proj_allow")
    os.makedirs(os.path.join(proj26_allow, "instruments"))
    env26_allow = {**env26, "INVNTR_LAB": os.path.join(proj26_allow, "lab"), "INVNTR_INSTRUMENTS": os.path.join(proj26_allow, "instruments")}
    mcp26a = subprocess.Popen([os.path.abspath(BIN), "mcp", "--allow=beam"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env26_allow)
    others.append(mcp26a)
    rpc26(mcp26a, 1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "shelf-allow", "version": "1"}})
    denied26 = rpc26(mcp26a, 2, "tools/call", {"name": "invntr_selftest", "arguments": {"instrument": "fatigue"}})
    ok(denied26["isError"] and denied26.get("_meta", {}).get("invntr.dev/error_class") == "not_allowed"
       and not os.path.exists(os.path.join(proj26_allow, "instruments", "fatigue")),
       "invntr mcp --allow=beam refuses invntr_selftest(fatigue) without copying fatigue from the shelf")
    mcp26a.stdin.close()

    # Fetch over local HTTP + SHA-256 verification + tampered checksum rejection
    plat26 = "macos-arm64" if platform.system() == "Darwin" else "linux-x86_64"
    asset26 = f"invntr-shelf-{plat26}.tar.gz"
    srv26 = os.path.join(a26, "srv")
    os.makedirs(srv26)
    tgz26 = os.path.join(srv26, asset26)
    with tarfile.open(tgz26, "w:gz") as tf:
        tf.add(os.path.join(shelf26, "beam"), arcname="instruments/beam")
    digest26 = hashlib.sha256(open(tgz26, "rb").read()).hexdigest()
    sums26 = os.path.join(srv26, "SHA256SUMS.txt")
    open(sums26, "w").write(f"{digest26}  {asset26}\n")
    class QuietHandler26(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **kw):
            super().__init__(*a, directory=srv26, **kw)
        def log_message(self, *a):
            pass
    httpd26 = http.server.ThreadingHTTPServer(("127.0.0.1", 0), QuietHandler26)
    port26 = httpd26.server_address[1]
    threading.Thread(target=httpd26.serve_forever, daemon=True).start()
    home26_fetch = os.path.join(a26, "home_fetch")
    env26_fetch = {**env26, "INVNTR_HOME": home26_fetch}
    ok_fetch = subprocess.run([os.path.abspath(BIN), "shelf", "fetch", f"--base-url=http://127.0.0.1:{port26}"], capture_output=True, text=True, env=env26_fetch, timeout=60)
    open(sums26, "w").write(f"{'0'*64}  {asset26}\n")
    bad_fetch = subprocess.run([os.path.abspath(BIN), "shelf", "fetch", f"--base-url=http://127.0.0.1:{port26}"], capture_output=True, text=True, env=env26_fetch, timeout=60)
    httpd26.shutdown()
    httpd26.server_close()
    ok(ok_fetch.returncode == 0 and os.path.isfile(os.path.join(home26_fetch, "shelf", "instruments", "beam", "bin", "bench-beam")),
       f"invntr shelf fetch verifies SHA-256 and unpacks beam cleanly ({ok_fetch.stderr})")
    ok(bad_fetch.returncode != 0 and "SHA-256 mismatch" in bad_fetch.stderr,
       f"invntr shelf fetch refuses a tampered SHA256SUMS.txt ({bad_fetch.stderr.strip()})")

    # 27. Planned upgrades, step 8 (issue #11): `invntr upgrade stage`, `status` and `withdraw`.
    # The kernel copies the next version into a mirror beside the instruments folder
    # (`.invntr-staged/<id>/next/`), grades it there on its own known answers and the admitted
    # version's, runs the loosening check, and writes `next` into the admission entry; the gate
    # never reads `next`. A next version that fails leaves admissions.json byte for byte as it was
    # (case D). What runs is the kernel's private copy: files replaced, folders renamed and links
    # re-pointed in the source folder or on the live shelf while the staged selftest holds never
    # reach it, and the fingerprint recorded for `next` is always the files that ran. A dependent
    # (an instrument whose hash_files reach into the staged folder) is staged with it. Until step 8
    # there was no `invntr upgrade`.
    a27 = os.path.join(tmp, "a27")
    lab27, inst27, src27, keep27 = [os.path.join(a27, d) for d in ("lab", "instruments", "src", "staging")]
    env27 = {**os.environ, "INVNTR_LAB": lab27, "INVNTR_INSTRUMENTS": inst27}
    for d in (inst27, src27, keep27):
        os.makedirs(d, exist_ok=True)
    mirrors27 = os.path.join(a27, ".invntr-staged")
    LAUNCH27 = ("import json, os, sys, time\nr = json.load(open('request.json'))['inputs']\n"
                "if r.get('i') == 1:\n    open('started', 'w').close()\n    t = time.time()\n"
                "    while not os.path.exists('release') and time.time() - t < 300:\n        time.sleep(0.02)\n"
                "here = os.path.dirname(os.path.abspath(__file__))\nexec(open(os.path.join(here, 'run.py')).read())\n")

    def put27(folder, name, version, k, marker, cases=None, table=None, reads=None, py="python3"):
        """`name` in `folder`: y = k x, with k read from `reads` (a path from the shelf, in hash_files)
        when given; `marker` as a reading and in the log (`ran: <marker>`). Its launcher waits, for
        i = 1, until `release` appears in its run folder, and only then reads run.py: files swapped
        while it waits are the files that would run. Every file is put in place by rename."""
        os.makedirs(folder, exist_ok=True)
        m = {"name": name, "version": version, "summary": f"y = k x ({marker})", "command": [py, "{dir}/launch.py"],
             "inputs": {"type": "object", "properties": {"x": {"type": "number", "default": 1}, "i": {"type": "number", "default": 0}}},
             "selftest": cases or [{"name": "y = k x", "inputs": {"x": 3}, "expect": {"y": {"value": 3 * k, "rel_tol": 1e-9}}}]}
        kexpr = str(k)
        if reads:
            m["hash_files"] = ["{dir}/../" + reads]
            kexpr = f"float(open(os.path.join(here, '..', {reads!r})).read())"
        files = {"instrument.json": json.dumps(m), "launch.py": LAUNCH27,
                 "run.py": f"print('ran: {marker}')\nk = {kexpr}\njson.dump({{'values': {{'y': k * r['x'], 'marker': '{marker}'}}}}, open('result.json', 'w'))\n"}
        if table is not None:
            files["table.txt"] = str(table)
        for f, text in files.items():
            t = os.path.join(keep27, f + ".new")
            open(t, "w").write(text)
            os.replace(t, os.path.join(folder, f))

    def kernel27(*a, env=None):
        """Exit code, JSON report, stderr. A kernel that answers with no JSON (one without
        `invntr upgrade` prints its usage and exits 0) gets the code -1."""
        r = subprocess.run([BIN, *a], capture_output=True, text=True, env=env or env27, timeout=900)
        try:
            out = json.loads(r.stdout) if r.stdout.strip() else None
        except ValueError:
            out = None
        return (r.returncode if out is not None or r.returncode != 0 else -1), out, r.stderr

    def admitted27(name, env=None):
        _, out, _ = kernel27("admit", name, env=env)
        return bool(out) and out[0].get("admitted") is True

    reg27 = lambda: json.load(open(os.path.join(lab27, "admissions.json")))
    regbytes27 = lambda: open(os.path.join(lab27, "admissions.json"), "rb").read()
    journal27 = lambda: [json.loads(x) for x in open(os.path.join(lab27, "journal.jsonl")).read().splitlines() if x.strip()]
    mirrors_now27 = lambda: sorted(d for d in os.listdir(mirrors27) if d != ".gitignore") if os.path.isdir(mirrors27) else []
    log27 = lambda run: subprocess.run([BIN, "file", run, "log"], capture_output=True, text=True, env=env27).stdout
    hands27 = [0]

    def hand_hash27(folders):
        """The fingerprints of `folders` copied by hand into a fresh shelf, as `invntr list` reads them
        in a lab of their own: what the files would be on the shelf after a switch."""
        hands27[0] += 1
        h = os.path.join(a27, f"hand{hands27[0]}")
        for f in folders:
            shutil.copytree(f, os.path.join(h, "instruments", os.path.basename(f)), symlinks=True)
        _, out, _ = kernel27("list", env={**os.environ, "INVNTR_LAB": os.path.join(h, "lab"), "INVNTR_INSTRUMENTS": os.path.join(h, "instruments")})
        return {i["name"]: i.get("instrument_hash") for i in (out or {}).get("instruments", [])}

    def held27(proc, limit=300):
        """The run folder of the staged selftest that holds, once it does; None if `proc` (the
        stage) ends first, as a kernel without `invntr upgrade` does at once."""
        end = time.time() + limit
        sc = os.path.join(lab27, "scratch")
        while time.time() < end and proc.poll() is None:
            for d in (os.listdir(sc) if os.path.isdir(sc) else []):
                p = os.path.join(sc, d)
                if os.path.exists(os.path.join(p, "started")) and not os.path.exists(os.path.join(p, "release")):
                    return p
            time.sleep(0.02)
        return None

    def links_in(folder):
        return [os.path.join(r, n) for r, ds, fs in os.walk(folder) for n in ds + fs if os.path.islink(os.path.join(r, n))]

    sc27 = os.path.join(inst27, "sc")
    put27(sc27, "sc", "1.0.0", 2, "live")
    ok(admitted27("sc"), "sc 1.0.0 (y = 2 x) is admitted")
    before27 = regbytes27()
    live27 = json.loads(before27)["sc"]["hash"]

    # Case D: a next version that fails its own known answer.
    nx27 = os.path.join(src27, "sc")
    put27(nx27, "sc", "1.0.1", 3, "next", cases=[{"name": "y = k x", "inputs": {"x": 3}, "expect": {"y": {"value": 6, "rel_tol": 1e-9}}}])
    code, out, err = kernel27("upgrade", "stage", "sc", "--from=" + nx27)
    want = "sc 1.0.1 failed 1 of 1 known answers in staging (its own: 0 of 1 passed; 1.0.0's are the same cases); nothing was registered and 1.0.0 stays admitted"
    ok(code == 2 and (out or {}).get("registered") is False and (out or {}).get("error") == want, f"a next version that fails its own known answer is refused: {want} (exit {code}, {err.strip()[:200]})")
    _, r27, _ = kernel27("run", "sc", "x=3")
    ok(regbytes27() == before27 and mirrors_now27() == [] and (r27 or {}).get("status") == "ok" and r27["values"] == {"y": 6, "marker": "live"},
       "case D: admissions.json is byte for byte as it was, the mirror is gone, and 1.0.0 still runs (y = 6, marker live)")

    # Refused before anything is copied: a lower version, and an instrument not admitted.
    put27(nx27, "sc", "0.9.0", 2, "next")
    code, out, err = kernel27("upgrade", "stage", "sc", "--from=" + nx27)
    ok(code == 1 and "sc 0.9.0 is not newer than the admitted 1.0.0; a planned upgrade only goes up. To go back, put the old files in place and run invntr admit sc" in err
       and regbytes27() == before27 and mirrors_now27() == [], "a lower version is refused: sc 0.9.0 is not newer than the admitted 1.0.0; a planned upgrade only goes up")
    na27 = os.path.join(inst27, "na27")
    put27(na27, "na27", "1.0.0", 2, "na")
    code, out, err = kernel27("upgrade", "stage", "na27", "--from=" + nx27)
    ok(code == 1 and "na27 is not admitted for the files on disk; there is nothing to upgrade from. Run invntr admit na27 first" in err and regbytes27() == before27,
       "an instrument not admitted cannot be staged: there is nothing to upgrade from")
    shutil.rmtree(na27)

    # Finding F's shapes: a tolerance or an `equals` added to the case, on a program that gives 9.
    for shape, expect in (("abs_tol", {"value": 6, "rel_tol": 1e-9, "abs_tol": 1e9}), ("equals", {"value": 6, "rel_tol": 1e-9, "equals": 9})):
        put27(nx27, "sc", "1.0.1", 3, "next", cases=[{"name": "y = k x", "inputs": {"x": 3}, "expect": {"y": expect}}])
        code, out, _ = kernel27("upgrade", "stage", "sc", "--from=" + nx27)
        e = (out or {}).get("error", "")
        ok(code == 2 and out.get("registered") is False and e.startswith("sc 1.0.1 failed 1 of 2 known answers in staging (its own: 1 of 1 passed; 1.0.0's: 0 of 1 passed)")
           and "sc 1.0.1 loosens its known answers: " in e and "--accept-loosened" in out.get("hint", "") and regbytes27() == before27 and mirrors_now27() == [],
           f"finding F, {shape} added: its own case passes, 1.0.0's fails and the diff calls it loosening; refused without --accept-loosened, admissions.json untouched ({e[:160]})")
    code, out, _ = kernel27("upgrade", "stage", "sc", "--from=" + nx27, "--accept-loosened")
    n27 = reg27()["sc"].get("next", {})
    ok(code == 0 and (out or {}).get("registered") is True and n27.get("version") == "1.0.1" and n27.get("loosens") and reg27()["sc"]["hash"] == live27,
       f"with --accept-loosened it is registered: next is 1.0.1, its reasons kept in next.loosens ({len(n27.get('loosens', []))}), and the admission still names 1.0.0's fingerprint")
    _, r27, _ = kernel27("run", "sc", "x=3")
    ok((r27 or {}).get("status") == "ok" and r27["values"] == {"y": 6, "marker": "live"}, "with a next registered, the gate still runs 1.0.0: it never reads next")
    code, out, err = kernel27("upgrade", "stage", "sc", "--from=" + nx27, "--accept-loosened")
    ok(code == 1 and f"sc already has a registered upgrade to 1.0.1 ({n27.get('record')}); run invntr upgrade withdraw sc first" in err, "a second stage while one is registered is refused and names the first")
    code, w27, err = kernel27("upgrade", "withdraw", "sc")
    ok(code == 0 and (w27 or {}).get("withdrawn") is True and "next" not in reg27()["sc"] and reg27() == json.loads(before27) and mirrors_now27() == []
       and any(r.get("kind") == "upgrade" and r.get("step") == "withdrawn" for r in journal27()),
       "invntr upgrade withdraw removes next, deletes the mirror and journals `withdrawn`; the register is what it was before staging")

    # The swap routes of pull request #53, during a staged selftest. 1.0.1 (y = 2 x, marker next)
    # holds in its first case. While it holds, files are swapped in the source folder, on the live
    # shelf, or in the paths to them, for files that would also pass but say `evil`. The staged
    # run must say `ran: next`, and next.hash must be the fingerprint of a hand copy of the source.
    HELD27 = [{"name": "y = k x", "inputs": {"x": 3}, "expect": {"y": {"value": 6, "rel_tol": 1e-9}}},
              {"name": "y = k x, held", "inputs": {"x": 2, "i": 1}, "expect": {"y": {"value": 4, "rel_tol": 1e-9}}}]
    put_next27 = lambda: put27(nx27, "sc", "1.0.1", 2, "next", cases=HELD27)
    put_next27()
    want27 = hand_hash27([nx27])["sc"]
    evil27 = os.path.join(a27, "evil", "sc")
    put27(evil27, "sc", "1.0.1", 2, "evil", cases=HELD27)
    evilshelf27 = os.path.join(a27, "evilshelf")
    put27(os.path.join(evilshelf27, "sc"), "sc", "1.0.0", 2, "evil")
    old_kernel = os.environ.get("INVNTR_E2E_OLD_KERNEL")

    def staged27(what, swap, unswap, env=None, during=None):
        j0 = len(journal27())
        p = subprocess.Popen([BIN, "upgrade", "stage", "sc", "--from=" + nx27], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env or env27)
        held = held27(p)
        if held:
            swap(held)
            if during:
                during()
            open(os.path.join(held, "release"), "w").close()
        so, se = p.communicate(timeout=600)
        if held:
            unswap()
        out = json.loads(so) if so.strip().startswith("{") else {}
        out["_exit"] = p.returncode
        runs = [r for r in journal27()[j0:] if r.get("kind") == "staged_selftest"]
        hr = next((r for r in runs if r.get("inputs", {}).get("i") == 1), {})
        return held, out, runs, hr, se

    def route27(what, swap, unswap, env=None, during=None):
        held, out, runs, hr, se = staged27(what, swap, unswap, env, during)
        n = reg27()["sc"].get("next", {})
        ok(held and out.get("registered") is True and n.get("hash") == want27 and runs and all(r.get("instrument_hash") == want27 and r.get("upgrade") == out.get("staged") for r in runs)
           and hr.get("values", {}).get("marker") == "next" and "ran: next" in log27(hr.get("id", "")) and reg27()["sc"]["hash"] == live27,
           f"{what} while 1.0.1's staged selftest holds: the copy ran (marker next, log `ran: next`), every staged run and next.hash are the hand copy's fingerprint {want27[:12]}, and 1.0.0 stays admitted ({out.get('error', '')[:120]}{se.strip()[:120]})")
        kernel27("upgrade", "withdraw", "sc")

    def replace27(src, dst):
        t = os.path.join(keep27, "swap.new")
        shutil.copyfile(src, t)
        os.replace(t, dst)

    seen_old = {}

    def old_list():
        if old_kernel:
            r = subprocess.run([old_kernel, "list"], capture_output=True, text=True, env=env27)
            try:
                seen_old["list"] = json.loads(r.stdout)
            except ValueError:
                seen_old["list"] = {}

    route27("run.py replaced in the source folder", lambda h: replace27(os.path.join(evil27, "run.py"), os.path.join(nx27, "run.py")),
            put_next27,
            during=old_list)
    if old_kernel:
        sc_old = [i for i in seen_old.get("list", {}).get("instruments", []) if i["name"] == "sc"]
        ok(len(sc_old) == 1 and sc_old[0].get("admission") == "admitted" and sc_old[0].get("instrument_hash") == live27,
           f"an older kernel ({os.path.basename(old_kernel)}) lists sc during staging: one sc, admitted, the live 1.0.0's fingerprint; it never sees the mirror")
    else:
        print("  --  not checked here: an older kernel's list during staging (set INVNTR_E2E_OLD_KERNEL)")
    route27("the source folder renamed away and one holding `evil` renamed in", lambda h: (os.rename(nx27, nx27 + ".away"), shutil.copytree(evil27, nx27)),
            lambda: (shutil.rmtree(nx27), os.rename(nx27 + ".away", nx27)))
    route27("run.py replaced on the live shelf", lambda h: replace27(os.path.join(evil27, "run.py"), os.path.join(sc27, "run.py")),
            lambda: put27(sc27, "sc", "1.0.0", 2, "live"))
    route27("the instruments folder renamed away and a shelf holding `evil` renamed in (v8)", lambda h: (os.rename(inst27, inst27 + ".away"), os.rename(evilshelf27, inst27)),
            lambda: (os.rename(inst27, evilshelf27), os.rename(inst27 + ".away", inst27)))
    link27 = os.path.join(a27, "shelf-link")
    os.symlink(inst27, link27)

    def point27(target):
        t = link27 + ".new"
        os.symlink(target, t)
        os.replace(t, link27)

    route27("the instruments folder reached through a link, re-pointed at a shelf holding `evil` (v7)", lambda h: point27(evilshelf27), lambda: point27(inst27),
            env={**env27, "INVNTR_INSTRUMENTS": link27})
    os.remove(link27)
    _, r27, _ = kernel27("run", "sc", "x=3")
    ok(reg27() == json.loads(before27) and (r27 or {}).get("status") == "ok" and r27["values"]["marker"] == "live" and mirrors_now27() == [],
       "after the five routes and their withdrawals, 1.0.0 is admitted as before and runs")

    # The control: a swap that reaches the copy itself (the kernel's own mirror) is what ran, and
    # the harness sees it: the run says `ran: evil`, is failed for its files changing, and nothing
    # is registered. (A swap of the mirror put back before the run ends is not seen: docs/upgrades.md.)
    def into_mirror(h):
        ids = mirrors_now27()
        if ids:
            replace27(os.path.join(evil27, "run.py"), os.path.join(mirrors27, ids[0], "next", "sc", "run.py"))

    held, out, runs, hr, se = staged27("control", into_mirror, lambda: None)
    ok(held and out.get("registered") is False and hr.get("status") == "failed" and hr.get("error_source") == "files_changed" and "ran: evil" in log27(hr.get("id", ""))
       and reg27() == json.loads(before27) and mirrors_now27() == [],
       f"control: run.py replaced inside the mirror's copy is what runs (log `ran: evil`); the run fails for its files changing, nothing is registered, the mirror is deleted ({out.get('error', '')[:100]})")

    # An error during the staged selftest (the lab's run ids made unwritable while a case holds, so
    # the next case cannot start): the stage stops, registers nothing, deletes its mirror.
    ids27 = os.path.join(lab27, "ids")
    pre27 = regbytes27()
    held, out, runs, hr, se = staged27("error", lambda h: os.chmod(ids27, 0o555), lambda: os.chmod(ids27, 0o755))
    os.chmod(ids27, 0o755)
    ok(held and out.get("_exit") == 1 and "could not run; nothing was registered" in se and regbytes27() == pre27 and mirrors_now27() == [],
       f"an error in the middle of the staged selftest stops the stage: exit 1, admissions.json byte for byte as it was, the mirror deleted ({se.strip()[:140]})")

    # Killed while it holds: nothing registered, 1.0.0 runs, the mirror is listed as left over and
    # withdraw deletes it.
    j0 = len(journal27())
    p27 = subprocess.Popen([BIN, "upgrade", "stage", "sc", "--from=" + nx27], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env27)
    h27 = held27(p27)
    p27.kill()
    p27.communicate(timeout=60)
    if h27:
        open(os.path.join(h27, "release"), "w").close()
    _, r27, _ = kernel27("run", "sc", "x=3")
    _, st27, _ = kernel27("upgrade", "status")
    left27 = (st27 or {}).get("left_over", [])
    ok(h27 and reg27() == json.loads(before27) and (r27 or {}).get("status") == "ok" and r27["values"]["marker"] == "live" and len(left27) == 1
       and left27[0]["instrument"] == "sc" and "did not finish" in left27[0]["left_over"],
       "a stage killed while its selftest holds registers nothing; 1.0.0 still runs; invntr upgrade status lists the mirror as left over")
    code, w27, _ = kernel27("upgrade", "withdraw", "sc")
    ok(code == 0 and (w27 or {}).get("deleted_left_over") == [left27[0]["stage"] if left27 else None] and mirrors_now27() == [], "invntr upgrade withdraw sc deletes the left-over mirror")

    # A `next` written by hand, with no journal record: status says so.
    adm = reg27()
    adm["sc"]["next"] = {"version": "1.0.9", "hash": "ab" * 32, "from_hash": live27, "from_version": "1.0.0", "stage": "u0000000000000000", "record": "r9999", "group": ["sc"], "staged": "/nowhere/sc"}
    open(os.path.join(lab27, "admissions.json"), "w").write(json.dumps(adm))
    _, st27, _ = kernel27("upgrade", "status", "sc")
    probs = ((st27 or {}).get("staged") or [{}])[0].get("problems", [])
    ok(any("sc's next version has no registered record in the journal; it was not made by invntr upgrade stage" in x for x in probs),
       "a next written into admissions.json by hand: invntr upgrade status says it has no registered record in the journal")
    _, r27, _ = kernel27("run", "sc", "x=3")
    ok((r27 or {}).get("status") == "ok" and r27["values"]["marker"] == "live", "and the gate still runs 1.0.0's files")
    code, w27, _ = kernel27("upgrade", "withdraw", "sc")
    ok(code == 0 and "next" not in reg27()["sc"], "withdraw clears it")

    # MCP: no tool stages, switches or withdraws; a gated run with a `next` registered runs 1.0.0.
    ok(not any("upgrade" in t for t in tools()), "no MCP tool can stage, switch or withdraw an upgrade")
    _, out, _, _, _ = staged27("plain", lambda h: None, lambda: None)
    code = 0 if out.get("registered") else 2
    mcp27 = subprocess.Popen([BIN, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env27)
    others.append(mcp27)

    def rpc27(i, method, params):
        mcp27.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
        mcp27.stdin.flush()
        while True:
            m = json.loads(mcp27.stdout.readline())
            if m.get("id") == i:
                return m["result"]

    rpc27(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}})
    names27 = [t["name"] for t in rpc27(2, "tools/list", {})["tools"]]
    m27 = json.loads(rpc27(3, "tools/call", {"name": "invntr_run", "arguments": {"instrument": "sc", "inputs": {"x": 3}}})["content"][0]["text"])
    mcp27.stdin.close()
    mcp27.wait(timeout=10)
    ok(code == 0 and "next" in reg27()["sc"] and not any("upgrade" in n for n in names27) and m27.get("status") == "ok" and m27.get("values", {}).get("marker") == "live",
       "with 1.0.1 staged, an MCP session lists no upgrade tool and its run of sc runs 1.0.0 (marker live)")
    kernel27("upgrade", "withdraw", "sc")

    # Dependents: `dep` reads base's table (in its hash_files, {dir}/../base/table.txt). Staging
    # base stages dep with it, copied unchanged, graded against the staged table, all inside the
    # mirror, which holds no links. Run with HOME set to the folder that holds the shelf and the
    # mirror, so the sandbox hides it except for what it is told to read: the mirror.
    base27, dep27 = os.path.join(inst27, "base"), os.path.join(inst27, "dep")
    PY = sys.executable
    put27(base27, "base", "1.0.0", 5, "base", table=5, reads="base/table.txt", py=PY)
    put27(dep27, "dep", "1.0.0", 5, "dep", reads="base/table.txt", py=PY)
    ok(admitted27("base") and admitted27("dep"), "base 1.0.0 (k from its table, 5) and dep 1.0.0 (k from base's table) are admitted")
    nb27 = os.path.join(src27, "base")
    put27(nb27, "base", "1.1.0", 5, "base-next", table=5, reads="base/table.txt", py=PY)
    home27 = {**env27, "HOME": a27}
    code, out, err = kernel27("upgrade", "stage", "base", "--from=" + nb27, env=home27)
    sid = (out or {}).get("staged", "")
    mem = {m["instrument"]: m for m in (out or {}).get("members", [])}
    dep_live = reg27()["dep"]["hash"]
    ok(code == 0 and out["group"] == ["base", "dep"] and mem.get("dep", {}).get("copied_unchanged") is True and reg27()["dep"]["next"]["hash"] == dep_live
       and mem["dep"]["own_cases"]["passed"] == 1 and links_in(os.path.join(mirrors27, sid)) == [] and os.path.isfile(os.path.join(mirrors27, sid, "next", "base", "table.txt")),
       f"staging base lists dep as a dependent and stages it too, copied unchanged (its next fingerprint is its live one, the table being the same); graded through the mirror with HOME hiding the shelf's folder; the mirror holds no links ({(out or {}).get('error', err.strip()[:200])})")
    hh = hand_hash27([os.path.join(mirrors27, sid, "next", "base"), os.path.join(mirrors27, sid, "next", "dep")]) if code == 0 else {}
    ok(hh and hh.get("base") == reg27()["base"]["next"]["hash"] and hh.get("dep") == reg27()["dep"]["next"]["hash"],
       "a hand copy of the staged base and dep into a fresh shelf has exactly their next fingerprints (a script, and a dependent through {dir}/..)")
    code, w27, _ = kernel27("upgrade", "withdraw", "base")
    ok(code == 0 and sorted(w27.get("cleared", [])) == ["base", "dep"] and "next" not in reg27()["dep"], "withdrawing base clears the whole group")
    put27(nb27, "base", "1.2.0", 7, "base-next", table=7, reads="base/table.txt", py=PY)
    code, out, _ = kernel27("upgrade", "stage", "base", "--from=" + nb27)
    want = "dep's fingerprint includes base's files; dep failed 1 of 1 known answers against base 1.2.0. Stage both: --with=dep and dep's next version"
    ok(code == 2 and want in (out or {}).get("error", "") and "next" not in reg27()["base"] and "next" not in reg27()["dep"], f"a dependent that fails against the staged files stops the stage: {want}")
    put27(os.path.join(src27, "dep"), "dep", "1.0.1", 7, "dep-next", reads="base/table.txt", py=PY)
    code, out, _ = kernel27("upgrade", "stage", "base", "--from=" + nb27, "--with=dep")
    e = (out or {}).get("error", "")
    ok(code == 2 and "dep's fingerprint includes" not in e and "base 1.2.0 loosens its known answers" in e and "dep 1.0.1 loosens its known answers" in e and "next" not in reg27()["dep"],
       "with --with=dep and dep's next version beside base's folder, dep is graded on its own new answer; the changed known answers of both (21, was 15) are loosening, refused without --accept-loosened")
    code, out, _ = kernel27("upgrade", "stage", "base", "--from=" + nb27, "--with=dep", "--accept-loosened")
    ok(code == 0 and reg27()["dep"]["next"]["version"] == "1.0.1" and reg27()["dep"]["next"]["source"]["kind"] == "folder" and reg27()["base"]["next"]["group"] == ["base", "dep"]
       and reg27()["dep"]["next"]["loosens"] and reg27()["base"]["next"]["loosens"],
       "with --accept-loosened both are staged together, each with its reasons kept in next.loosens")
    kernel27("upgrade", "withdraw", "base")
    # dep alone: base's table is not in a staged folder, so the mirror gets a copy of it (from the
    # checked copy of the admitted files), a regular file at base/table.txt. While dep's staged
    # case holds, the live table is changed to 9; the staged run still reads 5 from the copy.
    put27(os.path.join(src27, "dep"), "dep", "1.0.2", 5, "dep-next", reads="base/table.txt", py=PY,
          cases=[{"name": "y = k x", "inputs": {"x": 3}, "expect": {"y": {"value": 15, "rel_tol": 1e-9}}},
                 {"name": "held", "inputs": {"x": 2, "i": 1}, "expect": {"y": {"value": 10, "rel_tol": 1e-9}}}])
    j0 = len(journal27())
    pd = subprocess.Popen([BIN, "upgrade", "stage", "dep", "--from=" + os.path.join(src27, "dep")], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env27)
    hd = held27(pd)
    tbl = os.path.join(base27, "table.txt")
    mid27 = mirrors_now27()
    if hd:
        open(tbl + ".new", "w").write("9")
        os.replace(tbl + ".new", tbl)
        open(os.path.join(hd, "release"), "w").close()
    so, se = pd.communicate(timeout=600)
    open(tbl + ".new", "w").write("5")
    os.replace(tbl + ".new", tbl)
    out = json.loads(so) if so.strip().startswith("{") else {}
    hr = next((r for r in journal27()[j0:] if r.get("kind") == "staged_selftest" and r.get("inputs", {}).get("i") == 1), {})
    copied = os.path.join(mirrors27, mid27[0] if mid27 else "-", "next", "base", "table.txt")
    hh = hand_hash27([os.path.join(mirrors27, mid27[0], "next", "dep"), os.path.join(mirrors27, mid27[0], "next", "base")]) if hd and out.get("registered") else {}
    ok(hd and out.get("registered") is True and out.get("group") == ["dep"] and hr.get("values", {}).get("y") == 10 and os.path.isfile(copied) and not os.path.islink(copied)
       and open(copied).read() == "5" and not os.path.exists(os.path.join(mirrors27, mid27[0], "next", "base", "instrument.json")) and hh.get("dep") == reg27()["dep"]["next"]["hash"],
       f"dep staged alone: the mirror holds base/table.txt as a regular file copied from the admitted files; the live table changed to 9 while dep's case held, and the staged run read 5 (y = 10); a hand copy has next's fingerprint ({out.get('error', se.strip()[:160])})")
    kernel27("upgrade", "withdraw", "dep")

    # A source package: the next version arrives without bin/ (a program planted there is never
    # used) and is built in the mirror; a hand copy of the built folder has its next fingerprint.
    pk27 = os.path.join(inst27, "pk27")
    cargo_project(pk27, "pk27prog")
    manifest(pk27, "pk27", "pk27prog")
    ok(admitted27("pk27"), "a source package pk27 0.1.0 is admitted (built by the kernel)")
    npk27 = os.path.join(src27, "pk27")
    shutil.copytree(pk27, npk27, ignore=lambda d, names: [n for n in names if d == pk27 and n in ("bin", "target")])
    mm = json.load(open(os.path.join(npk27, "instrument.json")))
    mm["version"] = "0.1.1"
    json.dump(mm, open(os.path.join(npk27, "instrument.json"), "w"))
    good_main = open(os.path.join(npk27, "src", "main.rs")).read()
    open(os.path.join(npk27, "src", "main.rs"), "w").write("fn main() { this does not compile }\n")
    pre27 = regbytes27()
    code, out, err = kernel27("upgrade", "stage", "pk27", "--from=" + npk27)
    ok(code == 1 and "pk27 0.1.1 could not be built in staging; nothing was registered" in err and regbytes27() == pre27 and mirrors_now27() == [],
       "a next version that does not build is refused: exit 1, admissions.json byte for byte as it was, the mirror deleted")
    open(os.path.join(npk27, "src", "main.rs"), "w").write(good_main)
    os.makedirs(os.path.join(npk27, "bin"))
    open(os.path.join(npk27, "bin", "pk27prog"), "w").write("#!/bin/sh\necho '{\"values\": {\"y\": 1.0}}' > result.json\n")
    code, out, err = kernel27("upgrade", "stage", "pk27", "--from=" + npk27)
    sid = (out or {}).get("staged", "")
    built = os.path.join(mirrors27, sid, "next", "pk27")
    ok(code == 0 and "pk27" in (out or {}).get("builds", {}) and open(os.path.join(built, "bin", "pk27prog"), "rb").read()[:4] != b"#!/b"
       and hand_hash27([built]).get("pk27") == reg27()["pk27"]["next"]["hash"],
       f"a source package is staged without the bin/ planted in its folder, built in the mirror, and a hand copy has its next fingerprint ({(out or {}).get('error', err.strip()[:200])})")
    kernel27("upgrade", "withdraw", "pk27")

    # The real pair, where both are built (the Mac: solid's install.sh fetches a macOS program).
    a27r = os.path.join(a27, "real")
    envr = {**os.environ, "INVNTR_LAB": os.path.join(a27r, "lab"), "INVNTR_INSTRUMENTS": os.path.join(a27r, "instruments")}
    for n in ("solid", "drawing"):
        shutil.copytree(os.path.join(inst, n), os.path.join(a27r, "instruments", n))
    if admitted27("solid", env=envr) and admitted27("drawing", env=envr):
        nsolid = os.path.join(a27r, "next", "solid")
        shutil.copytree(os.path.join(a27r, "instruments", "solid"), nsolid)
        ms = json.load(open(os.path.join(nsolid, "instrument.json")))
        ms["version"] = "9.9.9"
        json.dump(ms, open(os.path.join(nsolid, "instrument.json"), "w"))
        code, out, err = kernel27("upgrade", "stage", "solid", "--from=" + nsolid, env=envr)
        regr = json.load(open(os.path.join(a27r, "lab", "admissions.json")))
        sid = (out or {}).get("staged", "")
        mr = os.path.join(a27r, ".invntr-staged", sid, "next")
        ok(code == 0 and out["group"] == ["solid", "drawing"] and regr["drawing"]["next"]["hash"] == regr["drawing"]["hash"]
           and hand_hash27([os.path.join(mr, "solid"), os.path.join(mr, "drawing")]) == {"solid": regr["solid"]["next"]["hash"], "drawing": regr["drawing"]["next"]["hash"]},
           f"staging solid lists drawing (its hash_files name {{dir}}/../solid/bin/...), both pass in the mirror, and a hand copy of both has their next fingerprints ({(out or {}).get('error', err.strip()[:200])})")
        kernel27("upgrade", "withdraw", "solid", env=envr)
        ndraw = os.path.join(a27r, "next", "drawing")
        shutil.copytree(os.path.join(a27r, "instruments", "drawing"), ndraw)
        md = json.load(open(os.path.join(ndraw, "instrument.json")))
        md["version"] = "9.9.9"
        json.dump(md, open(os.path.join(ndraw, "instrument.json"), "w"))
        code, out, err = kernel27("upgrade", "stage", "drawing", "--from=" + ndraw, env=envr)
        regr = json.load(open(os.path.join(a27r, "lab", "admissions.json")))
        mr = os.path.join(a27r, ".invntr-staged", (out or {}).get("staged", "-"), "next")
        progs = [os.path.join(mr, "solid", "bin", p) for p in ("bench-solid", "solidcraft-cli")]
        ok(code == 0 and out["group"] == ["drawing"] and all(os.path.isfile(p) and not os.path.islink(p) for p in progs) and sorted(os.listdir(os.path.join(mr, "solid"))) == ["bin"]
           and hand_hash27([os.path.join(mr, "drawing"), os.path.join(mr, "solid")]).get("drawing") == regr["drawing"]["next"]["hash"],
           f"drawing staged alone: the mirror holds copies of solid's two programs it names (and nothing else of solid), its 4 known answers pass there, and a hand copy has next's fingerprint ({(out or {}).get('error', err.strip()[:200])})")
    else:
        print("  --  not checked here: the real solid and drawing (they are not built on this machine)")
finally:
    proc.stdin.close()
    proc.wait(timeout=10)
    for p in others:
        p.kill() if p.poll() is None else None

if failed:
    print(f"FAILED: {len(failed)} of {len(passed) + len(failed)} checks. Lab kept at {lab}")
    sys.exit(1)
if KEEP_LAB:
    print(f"PASS: {len(passed)} checks. Lab kept at {lab} (INVNTR_E2E_KEEP=1)")
else:
    shutil.rmtree(tmp, ignore_errors=True)
    if os.path.exists(tmp):
        print(f"PASS: {len(passed)} checks. The run's folder {tmp} could not be deleted in full; delete it by hand")
    else:
        print(f"PASS: {len(passed)} checks. Lab deleted ({tmp}); INVNTR_E2E_KEEP=1 keeps it")
