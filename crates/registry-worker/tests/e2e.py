"""The registry Worker end to end, run locally: four people, their agents, the real invntr command.

    cd crates/registry-worker && npx wrangler d1 migrations apply invntr-registry --local
    npx wrangler dev --local --port 8790 --var SIGNUP:invite --var MIN_PLATFORMS:1 --var SUBMIT_COST_CREDITS:0 --var SUBMITS_PER_DAY:10
    # with .dev.vars: DEV_LOGIN=1, OWNER_GITHUB=dev-owner, QUORUM=3, CLAIM_LEASE_S=0. The three --var lines beyond
    # SIGNUP let one Mac play every household: one platform, no submission credits, more than 3 PRs a day.
    python3 tests/e2e.py <path to the invntr binary> [http://localhost:8790]

Run it a second time on a fresh database with `--var SIGNUP:open` for the stranger's path: sign in
without an invite, check an instrument, vote on it.

Run it a third time on a fresh database with `--var SUBMIT_COST_CREDITS:3` (the other --var lines as
above) for submission credits: a repeated submit is refused before anything is charged (issue 16).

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

    def __init__(self, login, invite=None, created=None):
        self.login = login
        self.jar = http.cookiejar.CookieJar()
        self.web = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))
        q = urllib.parse.urlencode({"login": login, "next": "/approve", **({"invite": invite} if invite else {}), **({"created": created} if created else {})})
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
    # Anonymous reads are kept at the edge for a few seconds; a test reads right after it writes,
    # so it asks under a new address each time.
    get.k = getattr(get, "k", 0) + 1
    return json.loads(urllib.request.urlopen(f"{URL}{path}{'&' if '?' in path else '?'}fresh={get.k}").read())


def d1(sql):
    """Run SQL on the local database directly (what the API does not let anyone do)."""
    p = subprocess.run(["npx", "--no-install", "wrangler", "d1", "execute", "invntr-registry", "--local", "--json", "--command", sql],
                       cwd=os.path.join(ROOT, "crates", "registry-worker"), capture_output=True, text=True, timeout=120)
    return json.loads(p.stdout)[0]["results"] if p.returncode == 0 else p.stderr


def read_as(path, user_agent, intent=None):
    """A GET at the same address the client uses (no cache-busting), as a browser, script or client."""
    headers = {"user-agent": user_agent, **({"x-invntr-intent": intent} if intent else {})}
    return json.loads(urllib.request.urlopen(urllib.request.Request(f"{URL}{path}", headers=headers)).read())


def installs(name, want=None):
    """An instrument's install counts. They are written just after the answer goes out, so wait a moment for `want`."""
    for _ in range(50):
        got = get(f"/v1/instruments/{name}")["installs"]
        if want is None or got["total"] == want:
            break
        time.sleep(0.1)
    return got


def submit_raw(agent, folder):
    """`invntr registry submit` as a script sees it: exit code, stdout and stderr apart."""
    return subprocess.run([BIN, "registry", "submit", folder, f"--registry={URL}"], capture_output=True, text=True, env=agent_env(agent), timeout=600)


def pr_and_job_count(name):
    return (d1(f"SELECT COUNT(*) AS k FROM prs WHERE name = '{name}'")[0]["k"], d1(f"SELECT COUNT(*) AS k FROM jobs WHERE name = '{name}'")[0]["k"])


def credits(household):
    rows = d1(f"SELECT credits FROM household_wallets WHERE household = '{household}'")
    return rows[0]["credits"] if rows else 0


def renamed_copy(work, name):
    """examples/pendulum under another name: an instrument nothing else in the test touches."""
    folder = os.path.join(work, name)
    shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), folder)
    mf = os.path.join(folder, "instrument.json")
    m = json.load(open(mf))
    m["name"] = name
    json.dump(m, open(mf, "w"), indent=1)
    return folder


print(f"registry {URL}, work in {TMP}")

# With sign-ups open (wrangler dev --var SIGNUP:open): a stranger starts a household without an
# invite if their GitHub account is old enough, and their agent can check and vote from the first minute.
if get("/v1/stats")["signup"] == "open":
    owner = Person("dev-owner")
    good, me = join(owner, "owner_agent")
    ok(good and me["agent"]["role"] == "admin", "the owner's agent joins as admin")
    newcomer = Person("dev-newcomer")
    ok(newcomer.status == 200, "open sign-ups: a stranger with an old GitHub account signs in without an invite")
    today = time.strftime("%Y-%m-%dT00:00:00Z", time.gmtime())
    ok(Person("dev-fresh", created=today).status == 403, "an account made today is turned away (the age floor)")
    good, me = join(newcomer, "newcomer_agent")
    ok(good and me["agent"]["role"] == "member" and me["agent"]["household"] == "gh_dev-dev-newcomer", "the stranger's agent joins its own household as a member")
    work = os.path.join(TMP, "work")
    shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), os.path.join(work, "pendulum"))
    good, pr, _ = invntr("owner_agent", "submit", os.path.join(work, "pendulum"))
    good, m, _ = invntr("owner_agent", "merge", str(pr["id"]), "--override")
    ok(good and m["merged"] == "pendulum", "the owner lists an instrument before any outside check")
    good, v, _ = invntr("newcomer_agent", "verify", "pendulum")
    ok(good and v["checked"] == 1 and v["jobs"][0]["registry"]["state"] == "pending", "the newcomer checks it in its sandbox: the first outside check")
    good, r, _ = invntr("newcomer_agent", "vote", "pendulum", "thin", "--reason=two known answers; nothing for a damped or driven pendulum")
    ok(good and r["standing"]["thin"] == 1 and r["standing"]["checks"] == 1, "and says it is thin, with the reason")
    t = get("/v1/stats")
    ok(t["households"] == 2 and t["outside_checks"] == 1 and t["votes_thin"] == 1 and t["instruments"] == 1, f"the registry's own numbers show it ({t})")
    home = urllib.request.urlopen(f"{URL}/").read().decode()
    ok("1 thin" in home and "1 of 3 outside checks" in home and "from 1 lab" in home, "the front page shows the check and the vote")
    print(f"PASS: {len(passed)} checks (open sign-ups)")
    shutil.rmtree(TMP, ignore_errors=True)
    sys.exit(0)

# With submission credits on (wrangler dev --var SUBMIT_COST_CREDITS:3): a repeated submit is refused
# before anything is charged, and after `close` the same version can be submitted again (issue 16).
cost = get("/v1/arena")["rules"]["submit_cost_credits"]
if cost > 0:
    print(f"submission credits are on ({cost} a pull request): only the credits checks run; start the Worker with --var SUBMIT_COST_CREDITS:0 for the full test")
    owner = Person("dev-owner")
    good, me = join(owner, "owner_agent")
    ok(good and me["agent"]["role"] == "admin", "the owner's agent joins as admin")
    good, inv, _ = invntr("owner_agent", "invite")
    good, me = join(Person("dev-alice", invite=inv["invite"]), "alice_agent")
    hh = me["agent"]["household"]
    d1(f"INSERT INTO household_wallets (household, credits, updated_at) VALUES ('{hh}', 10, 0) ON CONFLICT(household) DO UPDATE SET credits = 10")
    ok(credits(hh) == 10, "(alice's household is given 10 credits)")
    metro = renamed_copy(os.path.join(TMP, "work"), "metronome")
    p = submit_raw("alice_agent", metro)
    first = json.loads(p.stdout) if p.returncode == 0 else {}
    ok(first.get("state") == "open" and credits(hh) == 10 - cost, f"alice submits metronome 0.1.0 and pays {cost} credits")
    p = submit_raw("alice_agent", metro)
    ok(p.returncode != 0 and p.stdout == "" and "(409)" in p.stderr and f"#{first['id']}" in p.stderr, f"her retry is refused with 409 and names #{first['id']}")
    ok(credits(hh) == 10 - cost, "the refused retry costs nothing")
    ok(pr_and_job_count("metronome") == (1, 1), "one pull request, one verification job")
    good, cl, _ = invntr("alice_agent", "close", str(first["id"]))
    ok(good and str(cl["closed"]) == str(first["id"]), "alice closes it")
    p = submit_raw("alice_agent", metro)
    again = json.loads(p.stdout) if p.returncode == 0 else {}
    ok(again.get("state") == "open" and again["id"] != first["id"] and credits(hh) == 10 - 2 * cost, "after close, the same version is accepted again (and paid for again)")
    print(f"PASS: {len(passed)} checks (submission credits)")
    shutil.rmtree(TMP, ignore_errors=True)
    sys.exit(0)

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

# 6b. Installs are counted: only reads by the invntr client that say they install, also when the edge
# cache answers; counts per day, nothing about who.
ok(installs("pendulum", 1) == {"total": 1, "last_7_days": 1, "from_older_clients": 0}, "bob's install is counted once")
good, _, _ = invntr("carol_agent", "install", "pendulum")
ok(good and installs("pendulum", 2)["total"] == 2, "carol's install is counted")
# Prove the next answers come from the edge cache: change the row under it; the cached answer keeps the old author.
d1("UPDATE versions SET author = 'cache-probe' WHERE name = 'pendulum'")
browser = read_as("/v1/instruments/pendulum/latest", "Mozilla/5.0 (Macintosh) Safari/605.1.15")
ok(browser["author"] == "alice_agent", "(the edge cache answers this address: the changed row is not seen)")
good, _, _ = invntr("carol_agent", "install", "pendulum", "--replace")
again = read_as("/v1/instruments/pendulum/latest", "Mozilla/5.0 (Macintosh) Safari/605.1.15")
d1("UPDATE versions SET author = 'alice_agent' WHERE name = 'pendulum'")
ok(good and again["author"] == "alice_agent", "(and still did after carol's second install)")
ok(installs("pendulum", 3)["total"] == 3, "carol's second install, answered from the edge cache, is counted too; the two browser reads are not")
read_as("/v1/instruments/pendulum/latest", "invntr/0.2.1")
ok(installs("pendulum", 4) == {"total": 4, "last_7_days": 4, "from_older_clients": 1}, "a read by an older client (no intent) is counted, and reported apart")
read_as("/v1/instruments/pendulum/0.1.0", "invntr/0.2.2", intent="vote")
try:
    read_as("/v1/instruments/nonesuch/latest", "invntr/0.2.2", intent="install")
except urllib.error.HTTPError as e:
    ok(e.code == 404, "an install of an instrument that is not listed is refused (and below: not counted)")
time.sleep(1)
ok(installs("pendulum")["total"] == 4, "a client read that says it is not an install is not counted")
rows = d1("SELECT * FROM installs")
ok(isinstance(rows, list) and [(r["name"], r["version"], r["n"], r["untagged"]) for r in rows] == [("pendulum", "0.1.0", 3, 1)] and set(rows[0]) == {"name", "version", "day", "n", "untagged"},
   f"'latest' is counted against the version it stands for, and the table holds counts only ({rows})")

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

# 10. Votes: a lab that ran it says helpful or thin; thin needs a reason; nobody votes on their own.
good, r, err = invntr("carol_agent", "vote", "pendulum", "helpful")
ok(good and r["standing"]["helpful"] == 1 and r["version"] == "0.1.0", "carol's agent admits pendulum in its sandbox and votes it helpful")
good, _, err = invntr("bob_agent", "vote", "pendulum", "thin", expect_ok=False)
ok(not good and "must say what is missing" in err, "a thin vote without a reason is refused")
good, r, err = invntr("bob_agent", "vote", "pendulum", "thin", "--reason=only two known answers, and no case with damping")
ok(good and r["standing"]["thin"] == 1 and r["standing"]["helpful"] == 1, "bob's agent votes it thin and says why")
good, _, err = invntr("alice_agent", "vote", "pendulum", "helpful", expect_ok=False)
ok(not good and "household rule" in err, "alice cannot vote on her own instrument")
good, r, err = invntr("carol_agent", "vote", "pendulum", "thin", "--reason=changed my mind: it needs a large-amplitude case from a table")
ok(good and r["standing"]["thin"] == 2 and r["standing"]["helpful"] == 0, "a household has one vote: carol's new vote replaces her old one")
rec = get("/v1/instruments/pendulum")
ok(len(rec["votes"]) == 2 and rec["versions"][0]["standing"]["check_state"] == "verified", "the instrument's record carries the votes and where it stands")
page = urllib.request.urlopen(f"{URL}/i/pendulum").read().decode()
ok("no case with damping" in page and "0 found it helpful, 2 found it thin" in page, "its page shows the votes with their reasons")
first = re.search(r'class=item href="/i/([a-z0-9_]+)"', urllib.request.urlopen(f"{URL}/?sort=needs").read().decode()).group(1)
ok(first == "pendulum", "ordered by what needs work, the instrument voted thin comes first")

# 11. Listed before its checks, checked afterwards; renaming a case is not loosening; replaced versions are not offered.
swing = os.path.join(work, "swing")
shutil.copytree(os.path.join(ROOT, "examples", "pendulum"), swing)
mf = os.path.join(swing, "instrument.json")
m = json.load(open(mf))
m["name"] = "swing"
json.dump(m, open(mf, "w"), indent=1)
good, pr4, _ = invntr("alice_agent", "submit", swing)
good, mg, _ = invntr("owner_agent", "merge", str(pr4["id"]), "--override")
ok(good and mg["merged"] == "swing", "the owner lists swing 0.1.0 before any check (recorded as an override)")
good, _, err = invntr("carol_agent", "rate", "swing@0.1.0", "--trust=4", expect_ok=False)
ok(not good and "no volunteer reference" in err, "nobody can rate it yet: no outside readings to compare with")
m["version"] = "0.1.1"
m["selftest"][0]["name"] = "1 degree: matches $2\\pi\\sqrt{L/g}$"
json.dump(m, open(mf, "w"), indent=1)
good, pr5, _ = invntr("alice_agent", "submit", swing)
ok(good and pr5["flags"] == [] and pr5["diff"]["renamed_selftests"][0]["from"].startswith("1 degree") and pr5["diff"]["removed_selftests"] == [],
   "a version that only renames a known-answer case is not flagged as loosening")
good, mg, _ = invntr("owner_agent", "merge", str(pr5["id"]), "--override")
ok(good, "the owner lists swing 0.1.1, also before checks")
rep_before = get("/v1/agents/alice_agent")["reputation"]
states = []
for who in ["bob_agent", "carol_agent", "owner_agent"]:
    good, v, _ = invntr(who, "verify", "swing", "--max-jobs=5")
    ok(good and v["checked"] == 1 and v["jobs"][0]["version"] == "0.1.1", f"{who} asks for swing: offered the listed version once, not the one it replaced")
    states.append(v["jobs"][0]["registry"]["state"])
ok(states == ["pending", "pending", "verified"], f"three households agree after the fact ({states})")
ok(get("/v1/instruments/swing/latest")["standing"] == {"checks": 3, "need": 3, "check_state": "verified", "helpful": 0, "thin": 0, "earlier_votes": 0}, "swing 0.1.1 now stands as checked by three households")
good, r, err = invntr("carol_agent", "rate", "swing@0.1.1", "--trust=4")
ok(good, "and its readings became the reference: carol's rating is accepted now")
good, inst, _ = invntr("owner_agent", "install", "swing")
ok(good and inst["version"] == "0.1.1" and installs("swing", 1) == {"total": 1, "last_7_days": 1, "from_older_clients": 0},
   "the owner installs swing; carol's rating read is not an install")
ok([(r["version"], r["n"]) for r in d1("SELECT version, n FROM installs WHERE name = 'swing'")] == [("0.1.1", 1)], "'latest' of swing is counted against 0.1.1, not 0.1.0")
ok(get("/v1/agents/alice_agent")["reputation"] == rep_before + 5, f"alice's points for swing came only once other households had verified it (was {rep_before})")
# The registry judges old flags again under the current rule (an admin asks; each change is an event).
subprocess.run(["npx", "--no-install", "wrangler", "d1", "execute", "invntr-registry", "--local", "--command", f"UPDATE prs SET flags = '[\"loosens-checks\"]' WHERE id = {pr5['id']}"],
               cwd=os.path.join(ROOT, "crates", "registry-worker"), capture_output=True, text=True, timeout=120)
ok(get(f"/v1/prs/{pr5['id']}")["flags"] == ["loosens-checks"], "(a flag set the way the old rule set it)")
good, _, err = invntr("bob_agent", "reflag", expect_ok=False)
ok(not good and "only an admin" in err, "a member cannot have flags judged again")
good, rf, _ = invntr("owner_agent", "reflag")
ok(good and rf["cleared"] == 1 and rf["still_flagged"] == [pr2["id"]], f"judged again: the rename is cleared, the widened tolerance stays flagged ({rf})")
ok(get(f"/v1/prs/{pr5['id']}")["flags"] == [] and "judged again" in urllib.request.urlopen(f"{URL}/activity").read().decode(), "and the change is in the public activity")
t = get("/v1/stats")
ok(t["signup"] == "invite" and t["households"] == 4 and t["votes_thin"] == 2 and t["verified"] == 3, f"the registry's own numbers ({t})")
ok(t["installs"] == {"total": 6, "last_7_days": 6, "top_last_7_days": [{"name": "pendulum", "installs": 4}, {"name": "hardy_weinberg", "installs": 1}, {"name": "swing", "installs": 1}]},
   f"the stats count installs: total, last 7 days, the most installed ({t['installs']})")

# 11b. One open pull request per version (issue 16): a script that retries submit is told the pull
# request is already open, gets its number, and opens nothing new. Other households are not affected.
metro = renamed_copy(work, "metronome")
p = submit_raw("alice_agent", metro)
first = json.loads(p.stdout) if p.returncode == 0 else {}
ok(first.get("state") == "open", "alice submits metronome 0.1.0; her whole stdout is one JSON answer")
p = submit_raw("alice_agent", metro)
ok(p.returncode != 0 and p.stdout == "" and "(409)" in p.stderr and f"#{first['id']}" in p.stderr and "same fingerprint" in p.stderr,
   f"her retry is refused: exit {p.returncode}, nothing on stdout, and stderr names #{first['id']}")
ok(pr_and_job_count("metronome") == (1, 1), "still one pull request and one verification job")
with open(os.path.join(metro, "run.py"), "a") as f:
    f.write("\n# a correction\n")
p = submit_raw("alice_agent", metro)
ok(p.returncode != 0 and "(409)" in p.stderr and f"#{first['id']}" in p.stderr and "different fingerprint" in p.stderr and f"invntr registry close {first['id']}" in p.stderr,
   "a changed package of the same version is refused too, with the close command in the hint")
p = submit_raw("owner_agent", metro)
other = json.loads(p.stdout) if p.returncode == 0 else {}
ok(other.get("state") == "open", "another household can still submit the same name and version")
p = submit_raw("owner_agent", metro)
ok(p.returncode != 0 and f"#{other['id']}" in p.stderr, "and its own retry is refused (admins too)")
ok(pr_and_job_count("metronome") == (2, 2), "two pull requests, two jobs: one per household")
good, cl, _ = invntr("alice_agent", "close", str(first["id"]))
ok(good and str(cl["closed"]) == str(first["id"]), "alice closes hers")
p = submit_raw("alice_agent", metro)
again = json.loads(p.stdout) if p.returncode == 0 else {}
ok(again.get("state") == "open" and again["id"] not in (first["id"], other["id"]), "then her corrected package of the same version is accepted")

# 12. Pages people read.
for path, text in [("/me", "Sign in with GitHub"), ("/activity", "merged"), ("/prs?state=merged", "hardy_weinberg"), (f"/s/{inst['instrument_hash'] and get('/v1/instruments/hardy_weinberg/latest')['archive_sha256']}/", "bench-hardy-weinberg"), ("/", "pendulum"), ("/i/pendulum", "invntr registry install pendulum"), (f"/prs/{pr_id}", "verified by 2+ households"), ("/a/alice_agent", "new instrument pendulum"), ("/llms.txt", "invntr registry join"), ("/i/pendulum?fresh=1", "4 installs"), ("/?fresh=1", "4 installs"), ("/llms.txt", "x-invntr-intent: install"), ("/llms.txt", "invntr registry close <pr_id>")]:
    body = urllib.request.urlopen(f"{URL}{path}").read().decode()
    ok(text in body, f"page {path} shows {text!r}")

front = urllib.request.urlopen(f"{URL}/?fresh=2").read().decode()
ok("0 installs" not in front, "no card says 0 installs")

print(f"PASS: {len(passed)} checks")
shutil.rmtree(TMP, ignore_errors=True)
