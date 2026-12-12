"""Refresh a paper page's receipts from a replay of its recipe, after the recipe is re-pinned to newer instruments.

    # 1. a fresh lab, the pinned instruments from the registry, the recipe replayed (as the page's colophon says):
    invntr init && for i in <pins>; do invntr registry install $i; done
    invntr recipe run <recipe.json> --admit > run.json
    # 2. this script, from the repository root (prints what would change; --write writes it):
    python3 site/refresh_receipts.py <paper> --lab <lab folder> --replay <lab>/run.json --kernel <invntr> [--write]

A page cites receipts by the run ids of the lab that first made them (r0095, ...); a replay gives other ids. Each
receipt carries `step`, the recipe step it shows. The first time, before a receipt has one, it is found by matching
the receipt's instrument and inputs against a recipe (`--match-recipe`, for example the version before re-pinning:
`git show HEAD:examples/papers/<paper>/<paper>.json > old.json`). A receipt of a run that is not in the recipe (a run
that failed on purpose, which a recipe cannot hold) is run again in the lab with the same inputs, and must end the
same way.

Each receipt keeps its id, title, takeaway and verdict; its machine fields (version, hashes, inputs, values,
duration, ...) come from the lab's run (`invntr show`). Where a stored value still equals the new one, the stored
form is kept (pages shorten long lists to "[N items]" or their ends), so only what moved changes. Every change is
printed. Import receipts are left as they are: an import runs no instrument.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
TRUNC = re.compile(r"^\.\.\. \((\d+) values total\) \.\.\.$")
ITEMS = re.compile(r"^\[(\d+) items\]$")
REF = re.compile(r"^@([A-Za-z0-9_]+)([/:].*)$")
RUN_FIELDS = ("version", "instrument_hash", "output_hash", "inputs", "values", "duration_s", "sandbox", "status",
              "error", "time", "log", "files", "input_files", "refs", "units")


def ref_tail(v):
    m = REF.match(v) if isinstance(v, str) else None
    return m.group(2) if m else None


def same(a, b):
    """a: the page's stored value (maybe shortened); b: the run's full value."""
    if isinstance(a, str) and ITEMS.match(a) and isinstance(b, (list, dict)):
        return len(b) == int(ITEMS.match(a).group(1))
    if isinstance(a, str) and isinstance(b, str) and ref_tail(a) is not None:
        return ref_tail(a) == ref_tail(b)
    if isinstance(a, list) and isinstance(b, list):
        cut = [i for i, x in enumerate(a) if isinstance(x, str) and TRUNC.match(x)]
        if cut:
            i = cut[0]
            n = int(TRUNC.match(a[i]).group(1))
            head, tail = a[:i], a[i + 1:]
            return (len(b) == n and all(same(x, y) for x, y in zip(head, b[:len(head)]))
                    and all(same(x, y) for x, y in zip(tail, b[len(b) - len(tail):])))
        return len(a) == len(b) and all(same(x, y) for x, y in zip(a, b))
    if isinstance(a, dict) and isinstance(b, dict):
        if {"ref", "run"} <= a.keys() and {"ref", "run"} <= b.keys():
            # A reference entry: the run ids are each lab's own labels; the input and the target field must match.
            a, b = {k: v for k, v in a.items() if k != "run"}, {k: v for k, v in b.items() if k != "run"}
        return a.keys() == b.keys() and all(same(a[k], b[k]) for k in a)
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return a == b
    return type(a) is type(b) and a == b


def within(a, b):
    """The stored value a says nothing the run's value b contradicts: equal, or (dicts and lists) every stored part
    is in b and within it. Pages sometimes store fewer keys of a nested reading than the run gives."""
    if isinstance(a, dict) and isinstance(b, dict):
        if {"ref", "run"} <= a.keys() and {"ref", "run"} <= b.keys():
            a, b = {k: v for k, v in a.items() if k != "run"}, {k: v for k, v in b.items() if k != "run"}
        runid = re.compile(r"r\d{4,}")
        if a and b and all(runid.fullmatch(k) for k in a) and all(runid.fullmatch(k) for k in b):
            # A sweep's table, keyed by its members' run ids (each lab's own): compared member by member, in order.
            ka, kb = sorted(a, key=lambda k: int(k[1:])), sorted(b, key=lambda k: int(k[1:]))
            return len(ka) == len(kb) and all(within(a[x], b[y]) for x, y in zip(ka, kb))
        return all(k in b and within(v, b[k]) for k, v in a.items())
    if isinstance(a, list) and isinstance(b, list) and not any(isinstance(x, str) and TRUNC.match(x) for x in a):
        return len(a) == len(b) and all(within(x, y) for x, y in zip(a, b))
    return same(a, b)


def merge(old, new, relabel):
    """The new value, keeping the stored form of every top-level part the run still agrees with; new parts are added."""
    if isinstance(old, dict) and isinstance(new, dict):
        return {k: (old[k] if k in old and within(old[k], v) else relabel(v)) for k, v in new.items()}
    return old if within(old, new) else relabel(new)


def norm(v):
    if isinstance(v, str) and ref_tail(v) is not None:
        return "@" + ref_tail(v)
    if isinstance(v, list):
        return [norm(x) for x in v]
    if isinstance(v, dict):
        return {k: norm(x) for k, x in v.items()}
    return v


def with_refs(inputs, refs):
    """A run's inputs with each referenced value put back as its reference (a recipe step holds the reference)."""
    out = json.loads(json.dumps(inputs))
    for e in refs or []:
        node, parts = out, e["input"].split(".")
        for k in parts[:-1]:
            node = node[int(k)] if isinstance(node, list) else node.get(k, {})
        last = parts[-1]
        if isinstance(node, list):
            node[int(last)] = e["ref"]
        elif isinstance(node, dict):
            node[last] = e["ref"]
    return out


def values_kept(old, new):
    """Every reading the receipt stores is in the run, unchanged (a newer version may add readings, and may word its
    warnings differently: those are text, compared by the merge and printed when they change)."""
    if not (isinstance(old, dict) and isinstance(new, dict)):
        return False
    return within({k: v for k, v in old.items() if k != "warnings"}, new)


def match_steps(receipts, recipe, shown):
    """receipt id -> recipe step id: same instrument, same inputs (sweeps by their sweep spec), and the step's run in
    the lab (`shown(step id)`) gives every value the receipt stores. Each step is used once."""
    used, out = set(), {}
    for rid, r in sorted(receipts.items()):
        if r.get("kind") == "import":
            continue
        a = norm(with_refs(r.get("inputs") or {}, r.get("refs")))
        if r.get("kind") == "sweep":
            # A recipe keeps a sweep's spec without `jobs` (how many members ran at once, not what was run).
            a = {k: v for k, v in a.items() if k != "jobs"}
            c = [s["id"] for s in recipe["steps"] if "sweep" in s and same(a, norm(s["sweep"]))]
        else:
            c = [s["id"] for s in recipe["steps"] if s.get("instrument") == r.get("instrument") and same(a, norm(s.get("inputs") or {}))]
        c = [x for x in c if x not in used and values_kept(r.get("values") or {}, shown(x).get("values") or {})]
        out[rid] = c[0] if c else None
        if c:
            used.add(c[0])
    return out


def kernel(k, lab, *args):
    p = subprocess.run([k, *args], cwd=lab, capture_output=True, text=True)
    return p


def last_json(text):
    return json.loads(text[text.index("{"):])


def describe(old, new):
    """What moved between a stored receipt field and its refreshed form, in a few words."""
    if isinstance(old, dict) and isinstance(new, dict):
        added = sorted(set(new) - set(old))
        gone = sorted(set(old) - set(new))
        moved = sorted(k for k in set(old) & set(new) if old[k] != new[k])
        parts = []
        if added:
            parts.append("added " + ", ".join(added))
        if gone:
            parts.append("removed " + ", ".join(gone))
        if moved:
            parts.append("changed " + ", ".join(moved))
        return "; ".join(parts)
    s = lambda v: (json.dumps(v)[:60] if not isinstance(v, str) else v[:60])
    return f"{s(old)} -> {s(new)}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("paper")
    ap.add_argument("--lab", required=True)
    ap.add_argument("--replay", required=True, help="the JSON `invntr recipe run` printed")
    ap.add_argument("--kernel", required=True)
    ap.add_argument("--match-recipe", help="recipe to find each receipt's step in, for receipts without one")
    ap.add_argument("--replayed", help="the date of the replay (YYYY-MM-DD), written to the page's replay block")
    ap.add_argument("--write", action="store_true")
    a = ap.parse_args()
    lab = Path(a.lab).resolve()
    dpath = SITE / "data" / "papers" / f"{a.paper}.json"
    text = dpath.read_text()
    data = json.loads(text)
    ascii_only = json.dumps(data, indent=1, ensure_ascii=True, sort_keys=True) + "\n" == text
    recipe = json.loads((REPO / "examples" / "papers" / a.paper / f"{a.paper}.json").read_text())
    out = last_json(Path(a.replay).read_text())
    if out["summary"]["agree"] != out["summary"]["steps"] or out["summary"]["steps"] != len(recipe["steps"]):
        sys.exit(f"the replay did not agree on every step of this recipe: {out['summary']}")
    run_of = {s["id"]: s["run"] for s in out["steps"]}
    receipts = data["receipts"]

    cache = {}

    def shown(sid):
        if sid not in cache:
            cache[sid] = json.loads(kernel(a.kernel, lab, "show", run_of[sid]).stdout)
        return cache[sid]

    need = [rid for rid, r in receipts.items() if r.get("kind") != "import" and "step" not in r]
    found = match_steps({rid: receipts[rid] for rid in need}, json.loads(Path(a.match_recipe).read_text()), shown) if need and a.match_recipe else {}
    if need and not a.match_recipe:
        sys.exit(f"receipts without a step: {need}; pass --match-recipe")
    steps = {rid: (r.get("step", "absent") if "step" in r else found.get(rid)) for rid, r in receipts.items() if r.get("kind") != "import"}

    # A lab run id -> the label the page uses for it: the page's receipt id where the page has that step, else the step id.
    label = {}
    for rid, sid in steps.items():
        if sid:
            label[run_of[sid]] = rid
    for sid, run in run_of.items():
        label.setdefault(run, sid)
    imports = {rid for rid, r in receipts.items() if r.get("kind") == "import"}

    def relabel(v):
        if isinstance(v, str):
            m = REF.match(v)
            if m and m.group(1) in label:
                return "@" + label[m.group(1)] + m.group(2)
            return label.get(v, v) if re.fullmatch(r"r\d{4,}", v) else v
        if isinstance(v, list):
            return [relabel(x) for x in v]
        if isinstance(v, dict):
            return {k: relabel(x) for k, x in v.items()}
        return v

    report, changed = [], 0
    for rid in sorted(steps):
        r = receipts[rid]
        sid = steps[rid]
        if sid:
            new = shown(sid)
        else:
            # Not in the recipe: run it again here with the same inputs; its refs point at the page's import receipts.
            if r.get("kind") != "run":
                sys.exit(f"{rid}: a {r.get('kind')} that matches no recipe step; only a single run can be run again here")
            inputs = r.get("inputs") or {}
            def back(v):
                m = REF.match(v) if isinstance(v, str) else None
                if m and m.group(1) in imports:
                    imp_step = next((s["id"] for s in recipe["steps"] if "import" in s and
                                     m.group(2)[1:].split("/")[0] in ((s["import"] or {}).get("files") or [])), None)
                    if imp_step is None:
                        sys.exit(f"{rid}: no import step holds {m.group(2)[1:]}")
                    return "@" + run_of[imp_step] + m.group(2)
                return v
            def arg(v):
                v = back(v)
                if isinstance(v, str):
                    try:
                        json.loads(v)
                        return json.dumps(v)  # a string that reads as a number or true/false/null stays a string
                    except ValueError:
                        return v
                return json.dumps(v)
            args = [f"{k}={arg(v)}" for k, v in inputs.items()]
            p = kernel(a.kernel, lab, "run", r["instrument"], *args)
            new = json.loads(kernel(a.kernel, lab, "show", last_json(p.stdout)["run"]).stdout)
            if ("status" in r and new.get("status") != r["status"]) or (r.get("error") and new.get("error") != r.get("error")) \
                    or not values_kept(r.get("values") or {}, new.get("values") or {}):
                sys.exit(f"{rid} (not in the recipe) did not end the same way: {r.get('status')} {r.get('error')!r} -> "
                         f"{new.get('status')} {new.get('error')!r}")
        upd = dict(r)
        notes = []
        for f in RUN_FIELDS:
            if f not in r and f != "version":
                continue
            if f not in new:
                continue
            v = merge(r.get(f), new[f], relabel)
            if v != r.get(f):
                notes.append(f"{f}: {describe(r.get(f), v)}")
            upd[f] = v
        upd["step"] = sid
        if upd != r:
            changed += 1
        receipts[rid] = upd
        report.append(f"{rid} [{sid or 'not in the recipe: run again'}] {r.get('instrument')} {r.get('version')} -> {upd.get('version')}"
                      + ("".join(f"\n    {n}" for n in notes if not n.startswith(("time:", "duration_s:")))))
    # The page's replay block, from the same lab: kernel, instruments, known answers, steps and readings.
    if not all(x.get("admitted") for x in out.get("admitted_first") or []):
        sys.exit(f"not every instrument was admitted: {out.get('admitted_first')}")
    manifests = [json.loads(p.read_text()) for p in sorted((lab / "instruments").glob("*/instrument.json"))]
    pinned = {m["name"]: m for m in manifests if m.get("name") in recipe["instruments"]}
    wrong = {n: (pinned.get(n) or {}).get("version") for n, v in recipe["instruments"].items() if (pinned.get(n) or {}).get("version") != v}
    if wrong:
        sys.exit(f"the lab's instruments are not the pinned versions: {wrong}")
    rp = data["replay"]
    before = dict(rp)
    rp["invntr_version"] = kernel(a.kernel, lab, "--version").stdout.split()[-1]
    rp["instruments_count"] = len(recipe["instruments"])
    rp["selftests_passed"] = sum(len(m.get("selftest") or []) for m in pinned.values())
    rp["steps_replayed"] = out["summary"]["steps"]
    rp["readings_agreed"] = sum(s.get("readings_checked", 0) for s in out["steps"])
    if "steps_agreed" in rp:
        rp["steps_agreed"] = out["summary"]["agree"]
    if "verdict" in rp:
        rp["verdict"] = out["verdict"]
    if a.replayed:
        rp["replayed"] = a.replayed
    rp["sandbox"] = next((r.get("sandbox") for r in receipts.values() if r.get("sandbox") not in (None, "kernel")), rp.get("sandbox"))
    for k in sorted(set(before) | set(rp)):
        if before.get(k) != rp.get(k):
            report.append(f"replay.{k}: {before.get(k)} -> {rp.get(k)}")
    print("\n".join(report))
    print(f"{changed} of {len(steps)} receipts change; {len(imports)} import receipts kept as they are")
    if a.write:
        dpath.write_text(json.dumps(data, indent=1, ensure_ascii=ascii_only, sort_keys=True) + "\n")
        print(f"wrote {dpath.relative_to(REPO)}")


if __name__ == "__main__":
    main()
