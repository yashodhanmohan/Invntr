"""Record the real session the home page prints (site/data/session.json), the way a newcomer meets Invntr.

    python3 site/record_session.py --invntr <released invntr binary>

In a throwaway folder with an empty HOME (Rust is found through RUSTUP_HOME and CARGO_HOME, which
are passed on), it runs the released kernel exactly as a newcomer would: `invntr init`, then
`invntr registry install beam` from the public registry, a run before the instrument is built (the
kernel refuses it on the command line and writes no record), `invntr admit beam` (it builds beam from
source and runs its known answers), the run, and a replay of it. The page prints what came back,
shortened only by leaving fields out. It also records the MCP tools the released server lists (how.html, agents.md).
Nothing on the page is typed by hand.
"""
import argparse
import datetime
import json
import os
import platform
import subprocess
import tempfile
from pathlib import Path

SITE = Path(__file__).resolve().parent
RUN = ["support=cantilever", "load=point_end", "P=2000", "length=1.5"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--invntr", required=True, help="the released invntr binary")
    ap.add_argument("--date", default=datetime.date.today().isoformat())
    a = ap.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp) / "home"
        lab = Path(tmp) / "my-lab"
        home.mkdir()
        lab.mkdir()
        real = Path.home()
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin:" + str(real / ".cargo" / "bin"),
               "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(real / ".rustup")),
               "CARGO_HOME": os.environ.get("CARGO_HOME", str(real / ".cargo"))}

        def inv(*args):
            p = subprocess.run([a.invntr, *args], capture_output=True, text=True, env=env, cwd=lab)
            return p

        def last_json(text):
            for opener in ("[", "{"):
                i = text.find(opener)
                if i >= 0 and (opener == "{" or text.lstrip().startswith("[")):
                    return json.loads(text[i:])
            raise SystemExit(f"no JSON in: {text[-400:]}")

        version = inv("--version").stdout.strip()
        inv("init")
        installed = last_json(inv("registry", "install", "beam").stdout)
        unbuilt = inv("run", "beam", *RUN)
        journal = lab / "lab" / "journal.jsonl"
        records_after_unbuilt = len(journal.read_text().splitlines()) if journal.exists() else 0
        admitted = last_json(inv("admit", "beam").stdout)[0]
        ran = last_json(inv("run", "beam", *RUN).stdout)
        replay = last_json(inv("replay", ran["run"]).stdout)
        records = [json.loads(l) for l in journal.read_text().splitlines()]
        # The MCP tools the released server lists in this lab (beam installed and admitted), as a client sees them.
        msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": {"name": "record_session", "version": "1"}}},
                {"jsonrpc": "2.0", "method": "notifications/initialized"}, {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}]
        p = subprocess.run([a.invntr, "mcp", "--max-inline-tools=20"], input="\n".join(json.dumps(m) for m in msgs) + "\n",
                           capture_output=True, text=True, env=env, cwd=lab, timeout=120)
        listed = next(json.loads(l)["result"]["tools"] for l in p.stdout.splitlines() if l.strip() and json.loads(l).get("id") == 2)
        man = json.loads((lab / "instruments" / "beam" / "instrument.json").read_text())
    cases = [r for r in records if r.get("kind") == "selftest"]
    names = [c["name"] for c in man["selftest"]]
    out = {
        "recorded": a.date,
        "kernel": version,
        "platform": f"{platform.system()} {platform.machine()}",
        "instrument": "beam",
        "version": man["version"],
        "command": "invntr run beam " + " ".join(RUN),
        "install": {"version": installed.get("version"), "source_hash": installed.get("source_hash") or installed.get("instrument_hash")},
        "unbuilt": {"message": (unbuilt.stderr.strip() or unbuilt.stdout.strip()).splitlines()[-1], "exit": unbuilt.returncode,
                    "journal_records": records_after_unbuilt},
        "admission": {"admitted": admitted.get("admitted"), "source_hash": admitted.get("source_hash"),
                      "cases": [{"run": r["id"], "status": r["status"], "name": names[k] if k < len(names) else "",
                                 "values": r.get("values"), "sandbox": r.get("sandbox")} for k, r in enumerate(cases)]},
        "run": {"run": ran["run"], "status": ran["status"], "duration_s": ran.get("duration_s"), "inputs": ran.get("inputs"), "values": ran.get("values")},
        "mcp_tools": [{"name": x["name"], "description": x.get("description", "")} for x in listed if not x["name"].startswith("run_")],
        "mcp_run_tools": [x["name"] for x in listed if x["name"].startswith("run_")],
        "records": [{"run": r.get("id"), "kind": r.get("kind"), "status": r.get("status")} for r in records],
        "replay": {"run": replay.get("replay"), "of": replay.get("original"), "status": replay.get("status"),
                   "identical": replay.get("identical"), "instrument_changed": replay.get("instrument_changed")},
    }
    (SITE / "data" / "session.json").write_text(json.dumps(out, indent=1) + "\n")
    print(json.dumps(out, indent=1)[:3000])


if __name__ == "__main__":
    main()
