"""Shared parts of the reproducibility gate (issue #4): build a fixed set of compiled instruments,
install them in a scratch lab, admit them, and read what the three gates say.

Standard library only. Used by tests/repro/planted.py (one machine, builds planted wrong on
purpose) and tests/repro/twin.py (two machines, the same normal build on each).

The three gates:
  symbol   tools/check_maths.sh: a program that takes sin, exp, pow, ... from the operating system
  record   the build record in each run (docs/build-records.md): compiler, target, target
           features, flags, maths library, OS maths symbols
  bitwise  the readings' output hash: the exact text of every reading and every file a run wrote
"""

import json
import os
import re
import shutil
import subprocess
import sys

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))

# The fixed set: instrument -> pack. Why each one is here is in docs/reproducibility-gate.md.
SET = {
    "plate_bending": "science2",
    "filter_design": "science2",
    "transmission_line": "science2",
    "diffraction": "science2",
}

# Packs whose Cargo.toml has a path dependency on another pack.
PACK_DEPS = {"science2": ["science"]}

# Build-record fields the record gate compares. `sha256` is left out on purpose: it differs
# whenever the bits differ, so it says nothing about how the program was built. `built_by` is the
# same text for every build this test makes.
RECORD_FIELDS = ["compiler", "compiler_commit", "llvm", "cargo", "target", "target_features",
                 "rustflags", "profile", "libm", "os_maths_symbols"]

FOLD_FLAG = "-C llvm-args=-disable-fp-call-folding"


def say(*a):
    print(*a, flush=True)


def run(cmd, env=None, cwd=None, check=True, quiet=False):
    r = subprocess.run(cmd, env=env, cwd=cwd, capture_output=True, text=True)
    if check and r.returncode != 0:
        raise SystemExit(f"failed ({r.returncode}): {' '.join(cmd)}\n{r.stdout[-2000:]}\n{r.stderr[-4000:]}")
    return r


def clean_env(**extra):
    """This process's environment without any flag that would change a build behind the test's back."""
    env = {k: v for k, v in os.environ.items()
           if k not in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS", "CARGO_TARGET_DIR",
                        "INVNTR_LAB", "INVNTR_INSTRUMENTS", "INVNTR_HOME", "BENCH_LAB", "BENCH_INSTRUMENTS")
           and not k.startswith("CARGO_TARGET_") and not k.startswith("CARGO_PROFILE_")}
    env.update({k: v for k, v in extra.items() if v is not None})
    return env


def packs_of(names):
    out = {}
    for n in names:
        out.setdefault(SET[n], []).append(n)
    return out


def program(name):
    return "bench-" + name.replace("_", "-")


def copy_source(dest, packs):
    """Copy what the packs need to build into `dest`, keeping the repository's layout (the packs'
    path dependencies and packs/.cargo/config.toml are found by relative path). Build output, labs
    and installed programs are not copied."""
    skip = shutil.ignore_patterns("target", "lab", "__pycache__", "node_modules", ".wrangler")
    os.makedirs(dest, exist_ok=True)
    for f in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(os.path.join(REPO, f), os.path.join(dest, f))
    # A pack that depends on another pack's library (science2 on science) needs it beside it.
    needed = sorted(set(packs) | {d for p in packs for d in PACK_DEPS.get(p, [])})
    for d in ["src", "crates"] + [os.path.join("packs", p) for p in needed]:
        shutil.copytree(os.path.join(REPO, d), os.path.join(dest, d), ignore=skip, dirs_exist_ok=True)
    os.makedirs(os.path.join(dest, "packs", ".cargo"), exist_ok=True)
    shutil.copy2(os.path.join(REPO, "packs", ".cargo", "config.toml"), os.path.join(dest, "packs", ".cargo", "config.toml"))


def build(src, work, names, rustflags=None):
    """Build the named instruments' programs from `src` into `work/target`, install them into
    `work/instruments/<name>/bin/`, and write their build records into `work/home/builds/`.

    `rustflags=None` builds the normal way: packs/.cargo/config.toml decides the flags. A string
    sets RUSTFLAGS, which replaces that file's flags entirely (cargo's rule)."""
    target = os.path.join(work, "target")
    env = clean_env(CARGO_TARGET_DIR=target, RUSTFLAGS=rustflags)
    for pack, ns in packs_of(names).items():
        cmd = ["cargo", "build", "--release", "--locked"]
        for n in ns:
            cmd += ["--bin", program(n)]
        run(cmd, env=env, cwd=os.path.join(src, "packs", pack))
        for n in ns:
            dst = os.path.join(work, "instruments", n)
            if os.path.exists(dst):
                shutil.rmtree(dst)
            shutil.copytree(os.path.join(REPO, "instruments", n), dst, ignore=shutil.ignore_patterns("bin", "__pycache__"))
            os.makedirs(os.path.join(dst, "bin"))
            shutil.copy2(os.path.join(target, "release", program(n)), os.path.join(dst, "bin", program(n)))
    return target


def record(kernel, src, work, names, rustflags=None):
    """`invntr build-record` for each pack, in the same environment as the build (as
    packs/install.sh does). Records go to this build's own INVNTR_HOME, never ~/.invntr."""
    env = clean_env(CARGO_TARGET_DIR=os.path.join(work, "target"), RUSTFLAGS=rustflags, INVNTR_HOME=os.path.join(work, "home"))
    for pack in packs_of(names):
        run([kernel, "build-record", os.path.join(src, "packs", pack), "--instruments=" + os.path.join(work, "instruments"),
             "--by=tests/repro"], env=env)


def lab_env(work):
    return clean_env(INVNTR_LAB=os.path.join(work, "lab"), INVNTR_INSTRUMENTS=os.path.join(work, "instruments"),
                     INVNTR_HOME=os.path.join(work, "home"))


def admit(kernel, work):
    """Admit every instrument in this build's lab: each known answer runs once and is journalled."""
    r = run([kernel, "admit", "--all", "--summary"], env=lab_env(work), check=False)
    return {"exit": r.returncode, "out": (r.stdout + r.stderr).strip()[-1500:]}


def journal(path):
    """Runs `invntr agree` would pair, keyed the way it keys them: instrument, version and inputs
    as resolved. The latest run of a key wins, as in `agree`."""
    out = {}
    if not os.path.exists(path):
        return out
    for line in open(path):
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if r.get("kind") not in ("run", "selftest", "replay"):
            continue
        if r.get("sweep") is not None and not isinstance(r.get("sweep"), str):
            continue
        key = (r.get("instrument"), f"{r.get('version', '')}|{json.dumps(r.get('inputs'), sort_keys=True, separators=(',', ':'))}")
        out[key] = r
    return out


def bits(here, there):
    """Pair two journals; count runs and runs whose output hashes differ, per instrument."""
    a, b = journal(here), journal(there)
    per = {}
    for k, r in a.items():
        t = b.get(k)
        if t is None:
            continue
        p = per.setdefault(k[0], {"runs": 0, "bits_differ": 0, "status_differ": 0})
        p["runs"] += 1
        if r.get("status") != t.get("status"):
            p["status_differ"] += 1
        if not (isinstance(r.get("output_hash"), str) and r.get("output_hash") == t.get("output_hash")):
            p["bits_differ"] += 1
    return per


def agree(kernel, work, other_journal, names):
    """`invntr agree` run in this build's lab against another journal. Returns its JSON and exit code."""
    r = run([kernel, "agree", other_journal] + list(names), env=lab_env(work), check=False)
    try:
        report = json.loads(r.stdout)
    except ValueError:
        raise SystemExit(f"invntr agree did not print JSON (exit {r.returncode}):\n{r.stdout[-2000:]}\n{r.stderr[-2000:]}")
    return {"exit": r.returncode, "report": report}


def identical_counts(report):
    """From `agree`'s builds part: instrument -> (identical runs, runs), where it says."""
    out = {}
    for i in report.get("builds", {}).get("instruments", []):
        m = re.match(r"identical on (all )?(\d+)(?: of (\d+))? runs", i.get("readings", ""))
        if m:
            n = int(m.group(2))
            out[i["instrument"]] = (n, n) if m.group(1) else (n, int(m.group(3)))
    return out


def symbols(work, expect):
    """Run the symbol gate (tools/check_maths.sh) on this build's installed programs."""
    r = run(["sh", os.path.join(REPO, "tools", "check_maths.sh"), os.path.join(work, "instruments")], check=False)
    text = (r.stdout + r.stderr).strip()
    named = [l.split(" still takes", 1)[0] for l in text.splitlines() if " still takes from the system maths library" in l]
    m = re.search(r"check_maths: (\d+) pack programs, none takes", text)
    ok_count = int(m.group(1)) if m else None
    usable = r.returncode == 1 and bool(named) or r.returncode == 0 and ok_count == expect
    return {"exit": r.returncode, "out": text, "named": [os.path.basename(n) for n in named], "checked": ok_count,
            "usable": usable, "caught": r.returncode == 1 and bool(named)}


def records(work):
    """Build records of this build, by program: the fingerprint written by `invntr build-record`."""
    out = {}
    d = os.path.join(work, "home", "builds")
    for f in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        if f.endswith(".json"):
            fp = json.load(open(os.path.join(d, f))).get("fingerprint", {})
            out[fp.get("program")] = fp
    return out


def run_records(journal_path):
    """The build each run actually carried (the `build` field of its run record), by program."""
    out = {}
    for r in journal(journal_path).values():
        for p in (r.get("build") or {}).get("programs", []) or []:
            out.setdefault(p.get("program"), p)
    return out


def machine():
    rv = run(["rustc", "-vV"], check=False).stdout
    return {"platform": sys.platform, "uname": " ".join(os.uname()), "rustc": rv.splitlines()[0] if rv else None,
            "host": next((l.split(": ", 1)[1] for l in rv.splitlines() if l.startswith("host: ")), None)}
