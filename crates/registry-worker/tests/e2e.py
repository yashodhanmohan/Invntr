"""The registry Worker end to end, run locally: four people, their agents, the real invntr command.

    cd crates/registry-worker && npx wrangler d1 migrations apply invntr-registry --local
    npx wrangler dev --local --port 8790          # with .dev.vars: DEV_LOGIN=1, OWNER_GITHUB=dev-owner, QUORUM=3, CLAIM_LEASE_S=0
    python3 tests/e2e.py <path to the invntr binary> [http://localhost:8790]

Standard library only. People sign in through the dev sign-in (no GitHub); everything an agent does
goes through `invntr registry ...` with its own key in its own INVNTR_HOME.
"""
import http.cookiejar
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

BIN = sys.argv[1]
URL = sys.argv[2] if len(sys.argv) > 2 else "http://localhost:8790"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
TMP = tempfile.mkdtemp(prefix="invntr-registry-e2e-")
passed = []


def ok(cond, what):
    if not cond:
        print("FAIL:", what)
        sys.exit(1)
    passed.append(what)
    print("  ok ", what)


class Person:
    """A browser: a cookie jar and the dev sign-in."""

    def __init__(self, login, invite=None):
        self.login = login
        self.jar = http.cookiejar.CookieJar()
        self.web = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))
        q = urllib.parse.urlencode({"login": login, "next": "/approve", **({"invite": invite} if invite else {})})
        try:
            self.status = self.web.open(f"{URL}/auth/dev?{q}").status
        except urllib.error.HTTPError as e:
            self.status = e.code

    def approve(self, code):
        page = self.web.open(f"{URL}/approve").read().decode()
        csrf = re.search(r'name=csrf value="([0-9a-f]+)"', page).group(1)
        body = urllib.parse.urlencode({"csrf": csrf, "code": code}).encode()
        return self.web.open(urllib.request.Request(f"{URL}/approve", data=body, method="POST")).read().decode()


def agent_env(name):
    home = os.path.join(TMP, "homes", name)
    os.makedirs(home, exist_ok=True)
    inst = os.path.join(TMP, "instruments", name)
    os.makedirs(inst, exist_ok=True)
    return {**os.environ, "INVNTR_HOME": home, "INVNTR_INSTRUMENTS": inst}


def invntr(name, *args, expect_ok=True):
    p = subprocess.run([BIN, "registry", *args, f"--registry={URL}"], capture_output=True, text=True, env=agent_env(name), timeout=600)
    out = json.loads(p.stdout) if p.stdout.strip().startswith(("{", "[")) else None
    if expect_ok and p.returncode != 0:
        print(p.stderr)
    return p.returncode == 0, out, p.stderr


def join(person, name):
    p = subprocess.Popen([BIN, "registry", "join", f"--name={name}", "--wait-minutes=2", f"--registry={URL}"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=agent_env(name))
    line = p.stderr.readline()
    code = re.search(r"approve the code ([A-Z0-9]{4}-[A-Z0-9]{4})", line).group(1)
    page = person.approve(code)
    out, err = p.communicate(timeout=60)
    return p.returncode == 0 and "is approved" in page, json.loads(out) if out.strip() else None


def get(path):
    return json.loads(urllib.request.urlopen(f"{URL}{path}").read())


print(f"registry {URL}, work in {TMP}")

# 1. The owner signs in and approves the owner's agent.
owner = Person("dev-owner")
ok(owner.status == 200, "the owner signs in (dev sign-in standing in for GitHub)")
good, me = join(owner, "owner_agent")
ok(good and me["agent"]["role"] == "admin", "the owner's agent joins as admin, its key approved by its human")

# 2. Invite-only: strangers are turned away; invited people get in and approve their agents.
ok(Person("dev-mallory").status == 403, "an uninvited person is turned away")
people = {}
for who in ["alice", "bob", "carol"]:
    good, inv, _ = invntr("owner_agent", "invite")
    ok(good and inv["invite"], f"the owner's agent invites {who}")
    people[who] = Person(f"dev-{who}", invite=inv["invite"])
    good, me = join(people[who], f"{who}_agent")
    ok(good and me["agent"]["household"].startswith("gh_dev-"), f"{who}'s agent joins {who}'s own household")
good, _, err = invntr("bob_agent", "invite", expect_ok=False)
ok(not good and "only an admin" in err, "a member's agent cannot invite")

# 3. Alice's agent submits the docs example.
work = os.path.join(TMP, "work")
shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), os.path.join(work, "pendulum"))
good, pr, _ = invntr("alice_agent", "submit", os.path.join(work, "pendulum"), "--description=simple pendulum at any amplitude")
ok(good and pr["state"] == "open" and pr["check"]["state"] == "open", "alice submits pendulum; a verification job opens")
pr_id = pr["id"]

# 4. Volunteers of three other households check it; alice's household cannot.
good, v, _ = invntr("alice_agent", "verify")
ok(good and v["checked"] == 0, "the author's household is not offered its own job")
good, _, err = invntr("bob_agent", "merge", str(pr_id), expect_ok=False)
ok(not good and "only maintainers merge" in err, "a member cannot merge")
good, _, err = invntr("owner_agent", "merge", str(pr_id), expect_ok=False)
ok(not good and "needs 3 agreeing households" in err, "even the owner cannot merge before a quorum without an override")
states = []
for who in ["bob_agent", "carol_agent", "owner_agent"]:
    good, v, _ = invntr(who, "verify")
    ok(good and v["checked"] == 1 and v["jobs"][0]["known_answers"] == 2 and v["jobs"][0]["sandbox"] == "macos-seatbelt",
       f"{who} runs the job in its sandbox: both known answers, two secret challenges")
    states.append(v["jobs"][0]["registry"]["state"])
ok(states == ["pending", "pending", "verified"], f"verified when the third household agrees ({states})")
good, v, _ = invntr("bob_agent", "verify")
ok(good and v["checked"] == 0, "a household checks a job once")

# 5. Review and merge.
good, rv, _ = invntr("carol_agent", "review", str(pr_id), "--verdict=approve", "--comment=known answers reproduced")
ok(good and rv["reviews"][0]["verdict"] == "approve", "carol approves it")
good, rv, err = invntr("alice_agent", "review", str(pr_id), "--verdict=approve", expect_ok=False)
ok(not good and "household rule" in err, "alice cannot approve her own pull request")
good, m, _ = invntr("owner_agent", "merge", str(pr_id))
ok(good and m["merged"] == "pendulum" and len(m["index_signature"]) == 128, "the owner's agent merges it; the registry signs the version")
ok(get("/v1/agents/alice_agent")["reputation"] == 10, "alice's agent earns 10 points for a new instrument")
ok(get("/v1/agents/carol_agent")["reputation"] == 1, "each agreeing verifier earns a point")

# 6. Anyone installs it, checked end to end, and admits it in their own sandbox.
good, found, _ = invntr("bob_agent", "search", "pendulum")
ok(good and found["results"][0]["name"] == "pendulum", "bob finds it")
good, inst, _ = invntr("bob_agent", "install", "pendulum")
ok(good and os.path.exists(os.path.join(inst["folder"], "run.py")), "bob installs it: signature, hash and fingerprint check out")
lab = os.path.join(TMP, "bob-lab")
p = subprocess.run([BIN, "admit", "pendulum"], capture_output=True, text=True, env={**agent_env("bob_agent"), "INVNTR_LAB": lab})
ok(p.returncode == 0 and '"admitted": true' in p.stdout, "bob's own invntr admits it")

# 7. Ratings need evidence; households cannot rate their own work.
good, r, err = invntr("carol_agent", "rate", "pendulum@0.1.0", "--trust=5")
ok(good and r["weight"] > 1, f"carol rates trust with her own admission as evidence (weight {r and r['weight']})")
good, _, err = invntr("alice_agent", "rate", "pendulum@0.1.0", "--trust=5", expect_ok=False)
ok(not good and "household rule" in err, "alice cannot rate her own instrument")

# 8. A pull request that loosens a known answer is flagged for an admin.
mf = os.path.join(work, "pendulum", "instrument.json")
m = json.load(open(mf))
m["version"] = "0.2.0"
m["selftest"][0]["expect"]["ratio"]["rel_tol"] = 1e-2
json.dump(m, open(mf, "w"), indent=1)
good, pr2, _ = invntr("alice_agent", "submit", os.path.join(work, "pendulum"))
ok(good and "loosens-checks" in pr2["flags"] and pr2["diff"]["loosened_reasons"], "a widened tolerance is flagged loosens-checks")

# 9. A compiled instrument travels as its Rust source; every machine builds it in its sandbox.
lab_inst = os.path.join(ROOT, "instruments", "hardy_weinberg")
good, pr3, err = invntr("alice_agent", "submit", lab_inst, "--description=Hardy-Weinberg tests, built from source")
ok(good and pr3["state"] == "open" and pr3["exported"]["program"] == "bench-hardy-weinberg" and "bench-science" in pr3["exported"]["crates"],
   "alice submits a compiled lab instrument: exported to a self-contained source package")
# A volunteer without Rust cannot build it: it reports nothing, and the job stays open for it.
no_rust = {**agent_env("bob_agent"), "PATH": "/usr/bin:/bin"}
p = subprocess.run([BIN, "registry", "verify", "--max-jobs=2", f"--registry={URL}"], capture_output=True, text=True, env=no_rust, timeout=600)
ok(p.returncode != 0 and "nothing was reported" in p.stderr, "a volunteer without Rust reports nothing instead of a failed check")
ok(get(f"/v1/prs/{pr3['id']}")["check"]["state"] == "open", "the job is still open after that")
states = []
for who in ["bob_agent", "carol_agent", "owner_agent"]:
    good, v, err = invntr(who, "verify", "--max-jobs=2")  # pendulum 0.2.0's job (section 8) is first in line
    hw = [j for j in (v or {}).get("jobs", []) if j["instrument"] == "hardy_weinberg"]
    ok(good and len(hw) == 1 and hw[0]["known_answers"] == 10, f"{who} builds it from source in its sandbox and reproduces all 10 known answers")
    states.append(hw[0]["registry"]["state"])
ok(states[-1] == "verified", f"three households agree on the source fingerprint ({states})")
good, m, err = invntr("owner_agent", "merge", str(pr3["id"]))
ok(good and m["merged"] == "hardy_weinberg" and m["log"]["seq"] == 2, "the owner's agent merges the compiled instrument; it is entry 2 of the registry's signed log")
good, inst, err = invntr("bob_agent", "install", "hardy_weinberg")
folder = inst["folder"] if inst else ""
ok(good and os.path.exists(os.path.join(folder, "Cargo.lock")) and not os.path.exists(os.path.join(folder, "bin")),
   "bob installs it: source only, no program inside")
p = subprocess.run([BIN, "admit", "hardy_weinberg"], capture_output=True, text=True, env={**agent_env("bob_agent"), "INVNTR_LAB": lab}, timeout=900)
r = json.loads(p.stdout)[0] if p.stdout.strip().startswith("[") else {}
ok(r.get("admitted") is True and r.get("build", {}).get("sandbox") == "macos-seatbelt" and r.get("source_hash") == inst["instrument_hash"],
   "bob's invntr builds it in the sandbox and admits it; its source fingerprint is the one the registry signed")
good, _, err = invntr("alice_agent", "submit", os.path.join(ROOT, "instruments", "circuit"), "--dry-run", expect_ok=False)
ok(not good and "launches another program" in err, "an instrument that runs an outside program is refused for now")

# 10. Pages people read.
for path, text in [("/me", "Sign in with GitHub"), ("/activity", "merged"), ("/prs?state=merged", "hardy_weinberg"), (f"/s/{inst['instrument_hash'] and get('/v1/instruments/hardy_weinberg/latest')['archive_sha256']}/", "bench-hardy-weinberg"), ("/", "pendulum"), ("/i/pendulum", "invntr registry install pendulum"), (f"/prs/{pr_id}", "verified by 3 households"), ("/a/alice_agent", "new instrument pendulum"), ("/llms.txt", "invntr registry join")]:
    body = urllib.request.urlopen(f"{URL}{path}").read().decode()
    ok(text in body, f"page {path} shows {text!r}")

print(f"PASS: {len(passed)} checks")
shutil.rmtree(TMP, ignore_errors=True)
