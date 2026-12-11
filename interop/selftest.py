#!/usr/bin/env python3
"""Shows that interop/check.py fails when the server is wrong. Standard library only.

    python3 interop/selftest.py

It runs the check against the mock server as it is (every step must pass), then against the mock
broken four ways (MOCK_BREAK in mock_server.py). Each break must fail exactly the steps listed
below, with a message that says what went wrong, and no others. Last, --protocol-only against the
mock without its stable tools must pass, skipping the ten design steps.
"""
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
MOCK = ["--", sys.executable, os.path.join(HERE, "mock_server.py")]
CHECK = [sys.executable, os.path.join(HERE, "check.py")]

HELD = "not in the list the client holds"
CASES = {  # label: (MOCK_BREAK, extra check options, {step: words its failure must contain}, words the output must contain)
    "unbroken": ("", [], {}, None),
    # The server never says its list changed.
    "no-notify": ("no-notify", [], {"A5": "no notifications/tools/list_changed", "B2": "no notifications/tools/list_changed"}, None),
    # A revoked tool still runs.
    "revoked-runs": ("revoked-runs", [], {"A9": "was not refused", "A10": "not an isError result", "A11": "was not refused",
                      "B6": "was not refused"}, None),
    # A revoked call is reported refused, but its program ran anyway.
    "refused-runs": ("refused-runs", [], {"A9": "but a run happened", "A11": "but a run happened", "B6": "but a run happened"}, None),
    # The stable tools are gone: a client with an old list cannot reach the new tool.
    "no-meta": ("no-meta", [], {"A3": "listed", "A6": HELD, "A7": HELD, "A10": "naming a tool the client holds", "A11": HELD,
                 "C2": "names no tool the client holds", "C4": HELD, "C6": HELD, "C7": HELD},
                "protocol steps: 14 of 14 pass"),
    # A design without stable tools, checked on the protocol alone: passes, ten design steps skipped.
    "no-meta --protocol-only": ("no-meta", ["--protocol-only"], {}, "protocol steps: 14 of 14 pass"),
}

bad = 0
for label, (brk, extra, want, also) in CASES.items():
    out = subprocess.run(CHECK + extra + MOCK, capture_output=True, text=True, env={**os.environ, "MOCK_BREAK": brk})
    failed = dict(re.findall(r"^FAIL (\S+) .*\n\s+-> (.*)$", out.stdout, re.M))
    ok = (set(failed) == set(want) and all(w in failed[s] for s, w in want.items())
          and (out.returncode == 0) == (not want) and (also is None or also in out.stdout)
          and out.stdout.count("SKIP ") == (10 if "--protocol-only" in extra else 0))
    print(f"{'ok  ' if ok else 'BAD '} {label:<24} check exit {out.returncode}, failed {sorted(failed) or 'nothing'}")
    for s in sorted(failed):
        print(f"       {s}: {failed[s][:150]}")
    if not ok:
        bad += 1
        print(f"       wanted failures {sorted(want)}\n{out.stdout}{out.stderr}")
print("selftest: the check passes the mock, catches all four breaks, and --protocol-only works" if not bad else f"selftest: {bad} case(s) wrong")
sys.exit(1 if bad else 0)
