"""The planted-divergence test (issue #4): build the fixed set wrong on purpose and prove a gate
catches every wrong build, and that the normal build is never flagged.

    python3 tests/repro/planted.py [--kernel=target/release/invntr] [--work=DIR] [--keep]
    python3 tests/repro/planted.py --self-check [--evidence=DIR/evidence.json]

Five builds of the same instruments, each in its own target folder, records folder and lab:

  normal        the way packs/install.sh builds: packs/.cargo/config.toml switches off the
                compiler's folding of maths calls on constants
  normal-again  the same, from scratch, in a second target folder: the control. No gate may flag it
  fold-on       plant (a): RUSTFLAGS="" replaces the config's flags, so the compiler folds
                sin, exp, pow, ... of constants itself, with the building machine's maths library
  features      plant (b): the normal flags plus different target features (-C target-cpu=native,
                which on x86-64 adds fma and avx2)
  os-libm       plant (c): crates/portable-math swapped for an empty stub in a copy of the source,
                so the program takes sin, exp, pow, ... from the operating system

Each wrong build is compared with the normal one by three gates:

  symbol   caught when tools/check_maths.sh exits 1 and names the program
  record   caught when `invntr agree` lists a build-record field that differs (compiler, target,
           target features, flags, maths library, OS maths symbols; not the program's own hash)
  bitwise  caught when a paired run's output hash differs (the exact readings and files), or when
           `invntr agree` reports a disagreement by the instrument's own rule

The test fails when a wrong build is caught by no gate, when the control is flagged by any gate,
when a known answer fails in a normal build, when a plant is not real (its record does not show
the planted change), or when a gate cannot judge (no nm, no build record, no paired runs). The evidence is kept in evidence.json, and
--self-check re-judges it with each gate switched off, and with the control posing as a plant,
to show the test is not vacuous.
"""

import argparse
import copy
import json
import os
import platform
import shutil
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import repro  # noqa: E402

GATES = ["symbol", "record", "bitwise"]
PLANTS = ["fold-on", "features", "os-libm"]
STUB = (
    "//! Planted by tests/repro/planted.py: the portable maths removed. A program built with this\n"
    "//! takes sin, exp, pow, ... from the operating system's maths library.\n"
    "pub fn anchor() -> usize {\n    0\n}\n"
)


def feature_flags():
    """Plant (b)'s flags. The normal flag stays, so this plant changes only the target features.
    -C target-cpu=native adds features on any x86-64 machine newer than the 2003 baseline (fma,
    avx2 on GitHub's runners) and on Apple chips after the M1. On an M1, where native adds nothing,
    a feature is taken away instead (aes: no instrument uses it, and removing one is safe to run)."""
    native = f"{repro.FOLD_FLAG} -C target-cpu=native"
    base = repro.run(["rustc", "--print", "cfg"]).stdout
    if repro.run(["rustc", "--print", "cfg", "-C", "target-cpu=native"]).stdout != base:
        return native
    return f"{repro.FOLD_FLAG} -C target-feature=-aes"


VARIANTS = {
    "normal": None,
    "normal-again": None,
    "fold-on": "",
    "features": "computed",
    "os-libm": None,
}


def collect(kernel, work, names):
    ev = {"machine": repro.machine(), "kernel": repro.run([kernel, "--version"]).stdout.strip(), "instruments": names,
          "time": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "variants": {}}
    packs = sorted(set(repro.SET[n] for n in names))
    src = os.path.join(work, "src")
    repro.copy_source(src, packs)
    src_stub = os.path.join(work, "src-os-libm")
    repro.copy_source(src_stub, packs)
    with open(os.path.join(src_stub, "crates", "portable-math", "src", "lib.rs"), "w") as f:
        f.write(STUB)
    for v, flags in VARIANTS.items():
        if flags == "computed":
            flags = feature_flags()
        t0 = time.time()
        w = os.path.join(work, v)
        s = src_stub if v == "os-libm" else src
        repro.build(s, w, names, rustflags=flags)
        repro.record(kernel, s, w, names, rustflags=flags)
        ad = repro.admit(kernel, w)
        ev["variants"][v] = {"rustflags_env": flags, "admit": ad, "records": repro.records(w),
                             "symbol": repro.symbols(w, len(names)), "seconds": round(time.time() - t0, 1)}
        repro.say(f"built and admitted {v:13s} in {ev['variants'][v]['seconds']:6.1f} s  (admit exit {ad['exit']})")
    normal_journal = os.path.join(work, "normal", "lab", "journal.jsonl")
    ev["expected_runs"] = sum(p["runs"] for p in repro.bits(normal_journal, normal_journal).values())
    for v in VARIANTS:
        if v == "normal":
            continue
        w = os.path.join(work, v)
        a = repro.agree(kernel, w, normal_journal, names)
        ev["variants"][v]["agree"] = a
        ev["variants"][v]["bits"] = repro.bits(os.path.join(w, "lab", "journal.jsonl"), normal_journal)
        ev["variants"][v]["run_records"] = repro.run_records(os.path.join(w, "lab", "journal.jsonl"))
    ev["variants"]["normal"]["run_records"] = repro.run_records(normal_journal)
    return ev


# ---- judging: evidence in, verdict out. No building here, so --self-check can re-judge.

def gate_results(ev, v):
    """What each gate says about build `v` against the normal build: caught or not, and why. A gate
    that cannot judge says so in `error`."""
    x, normal = ev["variants"][v], ev["variants"]["normal"]
    out = {}
    sym = x["symbol"]
    if not sym["usable"] or not normal["symbol"]["usable"]:
        out["symbol"] = {"caught": False, "error": "check_maths.sh could not judge: " + sym["out"][-300:]}
    else:
        out["symbol"] = {"caught": sym["caught"], "why": sym["out"].splitlines()[0] if sym["out"] else ""}
    rep = x["agree"]["report"]
    b = rep.get("builds", {})
    fields = sorted({f.split(".")[-1] for i in b.get("instruments", []) for f in i.get("fields", {})} - {"sha256", "built_by"})
    unrec = [p for p, r in x["run_records"].items() if r.get("recorded") is False] + \
            [p for p, r in normal["run_records"].items() if r.get("recorded") is False]
    nulls = [f"{p}.{f}" for side in (x, normal) for p, r in side["run_records"].items() for f in repro.RECORD_FIELDS if r.get(f) is None]
    if b.get("not_recorded") or unrec or nulls or len(x["run_records"]) != len(ev["instruments"]):
        out["record"] = {"caught": False, "error": f"build records missing: not_recorded={b.get('not_recorded')} unrecorded={unrec} null fields={nulls[:6]} programs={sorted(x['run_records'])}"}
    else:
        out["record"] = {"caught": bool(fields), "why": ("fields differ: " + ", ".join(fields)) if fields else "every recorded field the same"}
    bits = x["bits"]
    runs = sum(p["runs"] for p in bits.values())
    differ = {n: p["bits_differ"] for n, p in bits.items() if p["bits_differ"]}
    compared = rep.get("compared", {}).get("runs")
    if runs != ev["expected_runs"] or compared != ev["expected_runs"]:
        out["bitwise"] = {"caught": False, "error": f"paired {runs} runs (agree compared {compared}), expected {ev['expected_runs']}"}
    else:
        # Cross-check with agree's own count of bit-identical runs where it gives one.
        mismatch = {n: c for n, c in repro.identical_counts(rep).items() if n in bits and c != (bits[n]["runs"] - bits[n]["bits_differ"], bits[n]["runs"])}
        if mismatch:
            out["bitwise"] = {"caught": False, "error": f"this test's bit count and agree's differ: {mismatch}"}
        else:
            dis = rep.get("disagree", [])
            caught = bool(differ) or bool(dis)
            why = (f"output hash differs on {sum(differ.values())} of {runs} runs ({', '.join(f'{n} {c}' for n, c in sorted(differ.items()))})" if differ
                   else f"identical bits on all {runs} runs")
            if dis:
                why += f"; agree: {rep.get('verdict')}"
            out["bitwise"] = {"caught": caught, "why": why}
    return out


def plant_is_real(ev, v):
    """The plant changed what it says it changed: read from the wrong build's own records."""
    recs, normal = ev["variants"][v]["records"], ev["variants"]["normal"]["records"]
    if len(recs) != len(ev["instruments"]):
        return f"{len(recs)} build records for {len(ev['instruments'])} programs"
    for p, r in recs.items():
        n = normal.get(p, {})
        if v == "fold-on" and (r.get("rustflags") is None or "disable-fp-call-folding" in r["rustflags"]):
            return f"{p}: rustflags still switch folding off: {r.get('rustflags')!r}"
        if v == "features" and (r.get("target_features") is None or r.get("target_features") == n.get("target_features")):
            return f"{p}: target features are the normal build's"
        if v == "os-libm" and not r.get("os_maths_symbols"):
            return f"{p}: takes no maths function from the operating system ({r.get('os_maths_symbols')!r})"
        if v in ("normal", "normal-again") and "disable-fp-call-folding" not in (r.get("rustflags") or ""):
            return f"{p}: the normal build lacks the folding flag: {r.get('rustflags')!r}"
    return None


def judge(ev, enabled=tuple(GATES), plants=tuple(PLANTS), control="normal-again", out=print):
    """Print one line per build and return the list of failures (empty: the test passes)."""
    fail = []
    for v in ("normal", control):
        # A known answer that fails in the normal builds fails the test, even if it fails the same
        # way in every build (then the gates would see nothing).
        if v in ev["variants"] and ev["variants"][v]["admit"]["exit"] != 0:
            fail.append(f"{v} build: a known answer fails (admit exit {ev['variants'][v]['admit']['exit']}): {' '.join(ev['variants'][v]['admit']['out'].split())[-300:]}")
    real = plant_is_real(ev, "normal")
    if real:
        fail.append(f"normal build: {real}")
    for v in [control] + list(plants):
        res = gate_results(ev, v)
        errors = [f"{g}: {res[g]['error']}" for g in enabled if res[g].get("error")]
        caught = [g for g in enabled if res[g].get("caught")]
        detail = "; ".join(f"{g}: {res[g].get('why') or res[g].get('error')}" for g in GATES)
        if v == control:
            ok = not caught and not errors
            out(f"{'ok  ' if ok else 'FAIL'} control {v:13s} flagged by: {', '.join(caught) or 'none'}  [{detail}]")
            if caught:
                fail.append(f"false alarm: the control build is flagged by {', '.join(caught)}")
        else:
            real = plant_is_real(ev, v)
            ok = bool(caught) and not real
            out(f"{'ok  ' if ok else 'FAIL'} plant   {v:13s} caught by: {', '.join(caught) or 'NOTHING'}  [{detail}]")
            if real:
                fail.append(f"plant {v} is not real: {real}")
            if not caught:
                fail.append(f"plant {v} is caught by no gate ({', '.join(enabled) or 'all gates off'})")
        fail += [f"{v}: gate cannot judge: {e}" for e in errors]
    return fail


def self_check(ev):
    """Re-judge the same evidence in ways that must fail, and show they do."""
    quiet = lambda *_: None  # noqa: E731
    results = []

    def expect_fail(what, **kw):
        f = judge(ev, out=quiet, **kw)
        results.append((what, bool(f), f[0] if f else "the test still passes"))

    full = judge(ev, out=quiet)
    results.append(("the real run, all gates on (must pass)", not full, full[0] if full else "passes"))
    for g in GATES:
        on = tuple(x for x in GATES if x != g)
        alone = [p for p in PLANTS if [x for x in GATES if gate_results(ev, p)[x].get("caught")] == [g]]
        if alone:
            expect_fail(f"{g} gate off: {', '.join(alone)} caught only by it", enabled=on)
        else:
            f = judge(ev, enabled=on, out=quiet)
            results.append((f"{g} gate off: every plant is also caught by another gate, so the test still passes (shown, not required)", True, "passes" if not f else f[0]))
    expect_fail("all gates off", enabled=())
    for g in GATES:
        if any(not gate_results(ev, p)[g].get("caught") for p in PLANTS):
            expect_fail(f"only the {g} gate on", enabled=(g,))
        else:
            results.append((f"only the {g} gate on: it alone catches every plant (shown, not required)", True, "passes"))
    # A null plant: the control build posing as a wrong build must come back "caught by nothing".
    null = copy.deepcopy(ev)
    null["variants"]["null-plant"] = copy.deepcopy(ev["variants"]["normal-again"])
    f = judge(null, plants=("null-plant",), out=quiet)
    results.append(("null plant (a second normal build posing as a wrong one)", bool(f), f[0] if f else "the test still passes"))
    # A known answer failing in the normal builds (the same way in all of them) must fail the test.
    ka = copy.deepcopy(ev)
    for v in ka["variants"].values():
        v["admit"]["exit"] = 2
    f = judge(ka, out=quiet)
    results.append(("a known answer failing in every build alike", bool(f), f[0][:160] if f else "the test still passes"))
    # False alarms: make each gate flag the control, by moving a plant's evidence into its place.
    for g, src in (("symbol", "os-libm"), ("record", "features"), ("bitwise", None)):
        fa = copy.deepcopy(ev)
        c = fa["variants"]["normal-again"]
        if g == "symbol":
            c["symbol"] = copy.deepcopy(ev["variants"][src]["symbol"])
        elif g == "record":
            c["agree"] = copy.deepcopy(ev["variants"][src]["agree"])
            c["agree"]["report"]["compared"] = ev["variants"]["normal-again"]["agree"]["report"]["compared"]
        else:
            n = next(iter(c["bits"]))
            c["bits"][n]["bits_differ"] = 1
            c["agree"]["report"]["builds"]["instruments"] = []
        if g == "symbol" and not c["symbol"]["caught"]:
            results.append((f"false alarm by the {g} gate: no plant tripped it, nothing to move", False, "cannot build this case"))
            continue
        f = judge(fa, out=quiet)
        results.append((f"false alarm: the control flagged by the {g} gate", bool(f), f[0] if f else "the test still passes"))
    bad = 0
    for what, good, why in results:
        print(f"{'ok  ' if good else 'FAIL'} {what}: {why}")
        bad += not good
    return bad


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--kernel", default=os.path.join(repro.REPO, "target", "release", "invntr"))
    ap.add_argument("--work", help="scratch folder (default: a new temporary folder)")
    ap.add_argument("--keep", action="store_true", help="keep the scratch folder")
    ap.add_argument("--self-check", action="store_true", help="re-judge saved evidence in ways that must fail")
    ap.add_argument("--evidence", help="evidence.json to write (or, with --self-check, to read)")
    a = ap.parse_args()
    if a.self_check:
        path = a.evidence or os.path.join(a.work or "", "evidence.json")
        ev = json.load(open(path))
        print(f"self-check on {path} ({ev['machine']['host']}, {ev['kernel']})")
        bad = self_check(ev)
        print(f"self-check: {'passed' if not bad else f'{bad} case(s) did not fail as they must'}")
        return 1 if bad else 0
    kernel = os.path.abspath(a.kernel)
    if not os.access(kernel, os.X_OK):
        raise SystemExit(f"no kernel at {kernel}: build it (cargo build --release --bin invntr) or pass --kernel=")
    if "build-record" not in repro.run([kernel, "help"], check=False).stdout:
        raise SystemExit(f"{kernel} cannot write build records (kernel 0.2.3 as released cannot): use a build of main")
    work = os.path.abspath(a.work) if a.work else tempfile.mkdtemp(prefix="invntr-repro-")
    if a.work and os.path.exists(work) and os.listdir(work):
        raise SystemExit(f"{work} is not empty: give a new folder")
    os.makedirs(work, exist_ok=True)
    names = sorted(repro.SET)
    print(f"planted-divergence test: {len(names)} instruments ({', '.join(names)}), {platform.machine()}, kernel {kernel}, scratch {work}")
    ev = collect(kernel, work, names)
    path = a.evidence or os.path.join(work, "evidence.json")
    with open(path, "w") as f:
        json.dump(ev, f, indent=1)
    fail = judge(ev)
    print(f"evidence: {path}")
    if fail:
        print("planted-divergence test FAILED:\n  " + "\n  ".join(fail))
    else:
        print(f"planted-divergence test passed: every wrong build caught, the control flagged by nothing ({ev['expected_runs']} known-answer runs per build)")
    if not a.keep:
        # Builds are large; the evidence is small and is all --self-check needs.
        for d in os.listdir(work):
            p = os.path.join(work, d)
            if os.path.abspath(p) != os.path.abspath(path):
                shutil.rmtree(p) if os.path.isdir(p) else os.remove(p)
        print("(builds removed; pass --keep to keep them)")
    return 1 if fail else 0


if __name__ == "__main__":
    sys.exit(main())
