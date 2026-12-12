"""Check the built site: every instrument has a page, every internal link resolves, no private
paths or e-mail addresses leak, every paper page has a findings ledger or says none was kept (and a ledger made from a published report lists
that report's corrections with what the page did about each), every
paper and claim check lists the instrument versions behind its receipts (with a notice where the
repository has a newer one), the planted cases in test_pages.py pass, and a rebuild is byte-identical.

    python3 site/build.py && python3 site/check.py
"""
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent
DIST = SITE / "dist"
REPO = SITE.parent


def digest():
    return {p.relative_to(DIST).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(DIST.rglob("*")) if p.is_file()}


ISSUE04 = {"page": "nature-660-rarefaction-shock.html", "findings": 24,
           "counts": {"confirmed": 7, "true but innocent": 11, "overstated": 5, "not reproduced": 1}}


def ledger_problems(text, name, folder):
    """A paper page needs its findings ledger (a file beside it with every finding, each shown on the page with a
    verdict and a reason) or the plain statement that none was kept."""
    m = re.search(r'<h2 id="findings-ledger" data-ledger="(kept|none)"(?: data-ledger-file="([^"]+)")?>', text)
    if not m:
        return [f"{name}: neither a findings ledger nor the statement that none was kept"]
    section = re.split(r"<h2[ >]", text[m.end():], maxsplit=1)[0]
    if m.group(1) == "none":
        return [] if "No findings ledger was kept for this paper" in section else [f"{name}: 'none kept' section without its statement"]
    f = folder / (m.group(2) or "")
    if not m.group(2) or not f.is_file():
        return [f"{name}: ledger file {m.group(2)!r} is missing"]
    led = json.loads(f.read_text())
    found = led.get("findings") or []
    out = []
    if not found:
        out.append(f"{name}: ledger {f.name} has no findings")
    for x in found:
        if not (str(x.get("verdict", "")).strip() and str(x.get("reason", "")).strip()):
            out.append(f"{name}: ledger finding {x.get('n')} has no verdict or no reason")
    findings_part, _, corr_part = section.partition('<details id="report-corrections">')
    shown = findings_part.count("<li><strong>")
    if shown != len(found):
        out.append(f"{name}: the page shows {shown} findings, the ledger has {len(found)}")
    later = led.get("later_findings") or []
    for x in later:
        if not all(str(x.get(k, "")).strip() for k in ("n", "date", "finding", "verdict", "reason")):
            out.append(f"{name}: later finding {x.get('n')} lacks a number, date, finding, verdict or reason")
    if section.count("<li data-later-finding=") != len(later):
        out.append(f"{name}: the page shows {section.count('<li data-later-finding=')} later findings, the ledger has {len(later)}")
    if f'href="{m.group(2)}"' not in section:
        out.append(f"{name}: the ledger section does not link {m.group(2)}")
    # A ledger made from a published report must list the report's corrections and what the page did about each,
    # show every one of them, and say how many were applied.
    import papers
    out += [f"{name}: {p}" for p in papers.corrections_problems(led)]
    cs = led.get("corrections") or []
    if cs:
        listed = corr_part.count("<li data-correction=")
        if listed != len(cs):
            out.append(f"{name}: the page lists {listed} of the report's corrections, the ledger has {len(cs)}")
        if f"of the {len(cs)} corrections and guardrails taken from it" not in findings_part:
            out.append(f"{name}: the ledger section does not say how many of the report's corrections were applied")
        if "This page was written or corrected after that report." in section:
            out.append(f"{name}: still says only 'written or corrected after that report'")
    return out


def versions_problems(text, name, folder, current):
    """A paper or claim-check page lists the instrument versions behind its receipts in a JSON file beside it; the page
    shows the notice exactly when the repository has a newer (or no longer has a) version of one of them."""
    import freshness as F
    m = re.search(r'id="receipt-versions" data-versions="(current|newer)"', text)
    if not m:
        return [f"{name}: no receipt-versions line or notice"]
    block = text[m.start():]
    j = re.search(r'href="([^"]+-versions\.json)"', block)
    if not j or not (folder / j.group(1)).is_file():
        return [f"{name}: no versions file linked beside the page"]
    rep = json.loads((folder / j.group(1)).read_text())
    out = []
    if rep.get("format") != F.FORMAT:
        out.append(f"{name}: {j.group(1)} has format {rep.get('format')!r}")
    for r in rep["instruments"]:
        want = F.status(r["recipe_version"], current.get(r["name"]))
        if r["status"] != want or r["repository_version"] != current.get(r["name"]):
            out.append(f"{name}: {r['name']} is {r['status']} in {j.group(1)}, the repository says {want}")
        if r["status"] != "current" and f"<code>{r['name']}</code>: the recipe used {r['recipe_version']}" not in re.sub(r"⟦/?[A-Z][^⟧]*⟧", "", block):
            out.append(f"{name}: the notice does not name {r['name']}")
    stale = any(r["status"] != "current" for r in rep["instruments"])
    if (m.group(1) == "newer") != stale or rep["receipts_current"] == stale:
        out.append(f"{name}: shows '{m.group(1)}' but its versions file says receipts_current={rep['receipts_current']}")
    return out


def registry_problems(dist=None, listing=None):
    """Each instrument page carries a registry-status block that matches the recorded listing; a shell block on a page of an
    instrument the registry does not list never installs it from the registry."""
    import html as H
    dist = dist or DIST
    reg = listing or json.loads((SITE / "data" / "registry_listing.json").read_text())
    out = []
    for page in sorted((dist / "instruments").glob("*.html")):
        if page.name == "index.html":
            continue
        name, text = page.stem, page.read_text()
        m = re.search(r'class="registry-status" data-registry="([a-z-]+)"(?: data-listed="([^"]+)")?', text)
        if not m:
            out.append(f"instruments/{page.name}: shows a version but does not say what the registry serves")
            continue
        r = (reg["instruments"].get(name) or {})
        lv = r.get("listed_version")
        want = "not-listed" if lv is None else ("listed" if lv == r.get("repository_version") else "older")
        if m.group(1) != want or (lv is not None and m.group(2) != lv):
            out.append(f"instruments/{page.name}: says registry {m.group(1)} {m.group(2)}, the listing says {want} {lv}")
        if lv is None:
            for b in re.finditer(r'<figure class="code" data-copy="shell">.*?<code[^>]*>(.*?)</code>', text, re.S):
                if f"registry install {name}" in H.unescape(re.sub(r"<[^>]+>", "", b.group(1))):
                    out.append(f"instruments/{page.name}: offers `invntr registry install {name}`, which the registry does not list")
    return out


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
    # Paper pages and claim checks: findings ledger, receipt versions; then the planted cases.
    import freshness as F
    current = F.current_versions()
    papers = sorted(p for p in (DIST / "papers").glob("*.html") if p.name != "index.html")
    if len(papers) < 4:
        problems.append(f"only {len(papers)} paper pages")
    for page in papers:
        problems += ledger_problems(page.read_text(), f"papers/{page.name}", page.parent)
    for page in papers + sorted((DIST / "checks").glob("*.html")):
        problems += versions_problems(page.read_text(), page.relative_to(DIST).as_posix(), page.parent, current)
    led4 = json.loads((DIST / "papers" / "nature-660-rarefaction-shock-ledger.json").read_text())
    got = {v: [f["verdict"] for f in led4["findings"]].count(v) for v in ISSUE04["counts"]}
    if len(led4["findings"]) != ISSUE04["findings"] or got != ISSUE04["counts"]:
        problems.append(f"Issue 04 ledger: {len(led4['findings'])} findings {got}, expected {ISSUE04['findings']} {ISSUE04['counts']}")
    # Every instrument page says what the public registry serves (site/data/registry_listing.json), and offers no install
    # command for an instrument the registry does not list.
    problems += registry_problems()
    # Every block a visitor can copy works pasted into a fresh interactive zsh or bash (site/copyblocks.py).
    import copyblocks as CB
    for page in sorted(DIST.rglob("*.html")):
        problems += CB.page_problems(page.read_text(), page.relative_to(DIST).as_posix())
    for f in sorted(list(DIST.rglob("*.md")) + list(DIST.rglob("*.txt"))):
        problems += CB.markdown_problems(f.read_text(), f.relative_to(DIST).as_posix())
    problems += CB.markdown_problems((SITE.parent / "README.md").read_text(), "README.md")
    import test_pages
    problems += [f"planted case: {x}" for x in test_pages.cases()]
    before = digest()
    # The rebuild uses the first build's date, so a build across midnight still compares like for like.
    built = json.loads(next((DIST / "papers").glob("*-versions.json")).read_text())["built"]
    env = dict(os.environ, INVNTR_SITE_DATE=built)
    subprocess.run([sys.executable, str(SITE / "build.py")], check=True, capture_output=True, env=env)
    if digest() != before:
        problems.append("a rebuild is not byte-identical")
    for p in problems:
        print("FAIL", p)
    print(f"{len(problems)} problems; {len(list(DIST.rglob('*.html')))} pages, {len(names)} instruments")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
