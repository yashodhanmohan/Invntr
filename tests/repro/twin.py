"""The two-machine agreement check (issue #4): the same fixed instruments, built the normal way on
two machines, must give the same bits.

On each machine:
    python3 tests/repro/twin.py lab --out=DIR [--kernel=target/release/invntr]
builds the fixed set the way packs/install.sh does, writes each program's build record, admits
every instrument (each known answer runs once) and leaves DIR/lab (the journal), DIR/builds
(the records) and DIR/machine.json: everything the comparison needs, small enough for a CI artifact.

Then, anywhere with a kernel and this repository:
    python3 tests/repro/twin.py compare HERE_DIR THERE_DIR [--kernel=...]
runs `invntr agree` in HERE's lab against THERE's journal and fails unless
  - every known-answer run of HERE has its twin in THERE (and the count is what HERE ran),
  - agree finds no disagreement by any instrument's rule, and
  - every paired run's output hash is the same: the exact readings and files, bit for bit.
Build differences (compiler, target, features) are printed as information, the way agree treats
them: two machines are expected to differ there.
"""

import argparse
import json
import os
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import repro  # noqa: E402


# Build settings that do not depend on the machine: two normal builds must have them equal.
SAME_ON_EVERY_MACHINE = ["rustflags", "profile", "libm", "os_maths_symbols"]


def make_lab(kernel, out, keep):
    names = sorted(repro.SET)
    if os.path.exists(out) and os.listdir(out):
        raise SystemExit(f"{out} is not empty: give a new folder")
    work = os.path.join(out, "build")
    src = os.path.join(work, "src")
    repro.copy_source(src, sorted(set(repro.SET.values())))
    repro.build(src, work, names)
    repro.record(kernel, src, work, names)
    ad = repro.admit(kernel, work)
    sym = repro.symbols(work, len(names))
    print(sym["out"])
    shutil.copytree(os.path.join(work, "lab"), os.path.join(out, "lab"), ignore=shutil.ignore_patterns("scratch"))
    shutil.copytree(os.path.join(work, "home", "builds"), os.path.join(out, "builds"))
    runs = repro.journal(os.path.join(out, "lab", "journal.jsonl"))
    info = dict(repro.machine(), kernel=repro.run([kernel, "--version"]).stdout.strip(), instruments=names, runs=len(runs),
                admit_exit=ad["exit"], check_maths_exit=sym["exit"])
    json.dump(info, open(os.path.join(out, "machine.json"), "w"), indent=1)
    if not keep:
        shutil.rmtree(work)
    print(f"lab ready: {out} ({info['host']}, {info['rustc']}, {len(runs)} known-answer runs, admit exit {ad['exit']})")
    if ad["exit"] != 0 or not sym["usable"] or sym["caught"]:
        print(ad["out"])
        return 1
    return 0


def compare(kernel, here, there):
    names = sorted(repro.SET)
    hj, tj = os.path.join(here, "lab", "journal.jsonl"), os.path.join(there, "lab", "journal.jsonl")
    for p in (hj, tj):
        if not os.path.isfile(p):
            raise SystemExit(f"no journal at {p}")
    mh = json.load(open(os.path.join(here, "machine.json")))
    mt = json.load(open(os.path.join(there, "machine.json")))
    print(f"here:  {mh['host']}  {mh['rustc']}  {mh['kernel']}  {mh['runs']} runs")
    print(f"there: {mt['host']}  {mt['rustc']}  {mt['kernel']}  {mt['runs']} runs")
    # agree reads the agreement rule from the instruments' manifests; the programs are not needed.
    tmp = tempfile.mkdtemp(prefix="invntr-twin-")
    try:
        os.makedirs(os.path.join(tmp, "instruments"))
        for n in names:
            shutil.copytree(os.path.join(repro.REPO, "instruments", n), os.path.join(tmp, "instruments", n),
                            ignore=shutil.ignore_patterns("bin", "__pycache__"))
        shutil.copytree(os.path.join(here, "lab"), os.path.join(tmp, "lab"))
        a = repro.agree(kernel, tmp, tj, names)
    finally:
        shutil.rmtree(tmp)
    rep = a["report"]
    expected = len(repro.journal(hj))
    bits = repro.bits(hj, tj)
    paired = sum(p["runs"] for p in bits.values())
    fail = []
    if expected == 0:
        fail.append("this lab has no runs")
    if paired != expected or rep.get("compared", {}).get("runs") != expected:
        fail.append(f"paired {paired} runs, agree compared {rep.get('compared', {}).get('runs')}, this lab made {expected}: some runs have no twin")
    if set(bits) != set(names):
        fail.append(f"instruments compared: {sorted(bits)}, expected {names}")
    if rep.get("disagree"):
        fail.append(f"agree: {rep.get('verdict')}")
    for n, c in repro.identical_counts(rep).items():
        if n in bits and c != (bits[n]["runs"] - bits[n]["bits_differ"], bits[n]["runs"]):
            fail.append(f"{n}: this script counts {bits[n]['runs'] - bits[n]['bits_differ']} identical runs, agree says {c[0]} of {c[1]}")
    # The settings that must be the same on every machine, read from the build each run carried.
    # Compiler, target and target features differ between two architectures by nature; these four
    # do not. A build with other flags can give the same bits today (the `features` plant does), so
    # the bits alone would pass it.
    rh, rt = repro.run_records(hj), repro.run_records(tj)
    for prog in sorted(set(rh) | set(rt)):
        a_, b_ = rh.get(prog), rt.get(prog)
        if a_ is None or b_ is None:
            fail.append(f"{prog}: no build record on {'this side' if a_ is None else 'the other side'}")
            continue
        for f in SAME_ON_EVERY_MACHINE:
            if a_.get(f) is None or b_.get(f) is None:
                fail.append(f"{prog}: build record has no {f} on {'this side' if a_.get(f) is None else 'the other side'}")
            elif a_[f] != b_[f]:
                fail.append(f"{prog}: built with different {f}: {json.dumps(a_[f])} here, {json.dumps(b_[f])} there")
    if len(rh) != len(names) or len(rt) != len(names):
        fail.append(f"build records for {len(rh)} programs here and {len(rt)} there, expected {len(names)} each")
    print(f"{'ok  ' if not any('build' in x for x in fail) else 'FAIL'} build settings ({', '.join(SAME_ON_EVERY_MACHINE)}) the same on both sides for {len(set(rh) & set(rt))} programs")
    for n in sorted(bits):
        p = bits[n]
        same = p["runs"] - p["bits_differ"]
        print(f"{'ok  ' if not p['bits_differ'] else 'FAIL'} {n:22s} identical bits on {same} of {p['runs']} runs")
        if p["bits_differ"]:
            fail.append(f"{n}: output hash differs on {p['bits_differ']} of {p['runs']} runs")
    print(f"agree (exit {a['exit']}): {rep.get('verdict')}")
    if fail:
        print("two-machine agreement FAILED:\n  " + "\n  ".join(fail))
        return 1
    print(f"two-machine agreement passed: {paired} runs of {len(bits)} instruments, identical bit for bit")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    lab = sub.add_parser("lab", help="build, record and admit the fixed set on this machine")
    lab.add_argument("--out", required=True)
    lab.add_argument("--keep", action="store_true", help="keep the build folder")
    cmp_ = sub.add_parser("compare", help="compare two such labs")
    cmp_.add_argument("here")
    cmp_.add_argument("there")
    for p in (lab, cmp_):
        p.add_argument("--kernel", default=os.path.join(repro.REPO, "target", "release", "invntr"))
    a = ap.parse_args()
    kernel = os.path.abspath(a.kernel)
    if not os.access(kernel, os.X_OK):
        raise SystemExit(f"no kernel at {kernel}: build it (cargo build --release --bin invntr) or pass --kernel=")
    if a.cmd == "lab":
        return make_lab(kernel, os.path.abspath(a.out), a.keep)
    return compare(kernel, os.path.abspath(a.here), os.path.abspath(a.there))


if __name__ == "__main__":
    sys.exit(main())
