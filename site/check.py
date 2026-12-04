"""Check the built site: every instrument has a page, every internal link resolves, no private
paths or e-mail addresses leak, and a rebuild is byte-identical.

    python3 site/build.py && python3 site/check.py
"""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent
DIST = SITE / "dist"
REPO = SITE.parent


def digest():
    return {p.relative_to(DIST).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(DIST.rglob("*")) if p.is_file()}


def main():
    problems = []
    # People see typeset text on both sites; the two copies must agree on the shared cases.
    sys.path.insert(0, str(SITE))
    import typeset
    problems += [f"typeset: {b}" for b in typeset.check()]
    # The site publishes the instruments whose admission its recorder ran (site/data/admissions.json).
    recorded = set(json.loads((SITE / "data" / "admissions.json").read_text()))
    names = sorted(p.parent.name for p in (REPO / "instruments").glob("*/instrument.json") if p.parent.name in recorded)
    for n in names:
        if not (DIST / "instruments" / f"{n}.html").exists():
            problems.append(f"no page for instrument {n}")
    if not (DIST / "project.html").exists():
        problems.append("no project.html (run site/record_case.py)")
    idx = json.loads((DIST / "instruments.json").read_text())
    if sorted(r["name"] for r in idx["results"]) != names:
        problems.append("instruments.json does not list exactly the instruments with a recorded admission")
    for page in DIST.rglob("*.html"):
        text = page.read_text()
        for href in re.findall(r'(?:href|src)="([^"]+)"', text):
            if href.startswith(("http://", "https://", "#", "mailto:")):
                continue
            target = (page.parent / href.split("#")[0]).resolve()
            if not target.exists():
                problems.append(f"{page.relative_to(DIST)}: broken link {href}")
    for f in DIST.rglob("*"):
        if f.is_file() and f.suffix in (".html", ".txt", ".md", ".json", ".css", ".js"):
            t = f.read_text()
            # The site once promised a lab the AI "can't fool". The real project shows why that was wrong; it must not come back.
            for stale_phrase in ("can't fool", "can&#x27;t fool", "Proof, printed"):
                if stale_phrase in t:
                    problems.append(f"{f.relative_to(DIST)}: old framing {stale_phrase!r}")
            # The lab is called Invntr. "Bench" may appear only inside the repository's address.
            # Instrument summaries are quoted from their manifests, which may not change without changing the
            # instrument's fingerprint; they are exempt.
            exempt = f.name == "instruments.json" or f.parent.name == "instruments"
            if not exempt and re.search(r"(?<![\w/.-])Bench(?![\w-])", t):
                problems.append(f"{f.relative_to(DIST)}: still says Bench")
            if "/Users/" in t or "/home/" in t:
                problems.append(f"{f.relative_to(DIST)}: contains a local path")
            if re.search(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}", t):
                problems.append(f"{f.relative_to(DIST)}: contains an e-mail address")
    before = digest()
    subprocess.run([sys.executable, str(SITE / "build.py")], check=True, capture_output=True)
    if digest() != before:
        problems.append("a rebuild is not byte-identical")
    for p in problems:
        print("FAIL", p)
    print(f"{len(problems)} problems; {len(list(DIST.rglob('*.html')))} pages, {len(names)} instruments")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
