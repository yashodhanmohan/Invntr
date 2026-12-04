"""Typesetting for the site: the kernel's own code, not a copy.

Every surface (the registry, this site, the viewer, published reports) shows text through
invntr-registry-core's `typeset` and `math`: math between $…$ parsed and set as MathML on pages,
older text without $ through the frozen guesses. This module asks the `invntr` program for it
(`invntr typeset`: one JSON string per line in, one record per line out), started once per build.

    python3 site/typeset.py     checks the program against the shared cases
                                (crates/registry-core/tests/typeset_cases.json)
"""
import json
import os
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
_proc = None
_cache = {}


def _program():
    for p in (os.environ.get("INVNTR_BIN"), os.path.join(REPO, "target", "release", "invntr")):
        if p and os.path.exists(p):
            return p
    # Not built yet: build it (the site needs the kernel's typesetting).
    subprocess.run(["cargo", "build", "--release", "-q", "--bin", "invntr"], cwd=REPO, check=True)
    return os.path.join(REPO, "target", "release", "invntr")


def _ask(text):
    global _proc
    text = text if isinstance(text, (int, float, dict)) else (text or "")
    key = json.dumps(text, sort_keys=True)
    if key in _cache:
        return _cache[key]
    if _proc is None:
        _proc = subprocess.Popen([_program(), "typeset"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
    _proc.stdin.write(json.dumps(text) + "\n")
    _proc.stdin.flush()
    rec = json.loads(_proc.stdout.readline())
    _cache[key] = rec
    return rec


def plain(s):
    return _ask(s)["plain"]


def html(s):
    return _ask(s)["html"]


def sentences(s):
    return _ask(s)["sentences"]


def number(x):
    """A number as a person writes it (the kernel's typeset::number): 10⁻⁶, 2.5 × 10¹¹, 0.345454."""
    if not isinstance(x, (int, float)) or isinstance(x, bool):
        return x if isinstance(x, str) else json.dumps(x)
    return _ask(x)["plain"]


def unit(u):
    """A unit string as people write it (the kernel's typeset::unit): m^2 -> m², deg -> °, 1 -> nothing."""
    if not isinstance(u, str):
        return ""
    return _ask({"unit": u})["plain"]


def error(s):
    """Why the math in this text is not accepted, or None."""
    return _ask(s)["error"]


def escape(t):
    return t.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;").replace("'", "&#x27;")


def check():
    cases = json.load(open(os.path.join(REPO, "crates", "registry-core", "tests", "typeset_cases.json")))
    bad = []
    for src, want in cases["plain"]:
        if plain(src) != want:
            bad.append(f"plain({src!r})\n   got  {plain(src)!r}\n   want {want!r}")
    for src, want in cases["html"]:
        if html(src) != want:
            bad.append(f"html({src!r})\n   got  {html(src)!r}\n   want {want!r}")
    for src, want in cases.get("units", []):
        if unit(src) != want:
            bad.append(f"unit({src!r})\n   got  {unit(src)!r}\n   want {want!r}")
    for src, want in cases["sentences"]:
        if sentences(src) != want:
            bad.append(f"sentences({src!r})\n   got  {sentences(src)!r}\n   want {want!r}")
    return bad


if __name__ == "__main__":
    bad = check()
    print("\n".join(bad) if bad else "typeset: the site gets the kernel's typesetting; all shared cases agree")
    sys.exit(1 if bad else 0)
