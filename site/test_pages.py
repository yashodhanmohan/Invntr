"""Planted cases for the paper-page rules (run by site/check.py, or alone: python3 site/test_pages.py).

Each case builds a page from made-up instruments, versions and ledgers in a temporary folder, so nothing
here depends on today's real version numbers or papers:
  - a recipe whose instrument has a newer version in the (planted) repository shows the notice;
  - one whose versions all match says its receipts are current, and shows no notice;
  - 0.10.0 counts as newer than 0.9.0; an instrument the repository no longer has is named;
  - a recipe that runs an instrument it does not pin, or a receipt whose version differs from the pin, stops the build;
  - a paper with no ledger says so plainly, and check.py fails a page that has neither a ledger nor that statement;
  - a ledger made from a published report must list its corrections, each with a known status, all shown on the page.
"""
import datetime
import json
import sys
import tempfile
from pathlib import Path

SITE = Path(__file__).resolve().parent
sys.path.insert(0, str(SITE))
import freshness as F  # noqa: E402

DAY = datetime.date(2031, 2, 3)


def plant(root, repo_versions, pins, runs=None):
    """A planted repository (instruments/<name>/instrument.json) and recipe; returns (recipe path, current versions)."""
    for name, ver in repo_versions.items():
        d = root / "instruments" / name
        d.mkdir(parents=True, exist_ok=True)
        (d / "instrument.json").write_text(json.dumps({"name": name, "version": ver}))
    steps = [{"id": n, "instrument": n, "inputs": {}, "readings": {}} for n in (runs if runs is not None else pins)]
    recipe = root / "planted.json"
    recipe.write_text(json.dumps({"format": "invntr-recipe-1", "name": "planted", "instruments": pins, "steps": steps}))
    return recipe, F.current_versions(root / "instruments")


def build_page(recipe, current, receipts=None):
    """The planted page, made by the same functions and page frame as a real paper page."""
    import build
    F.PUBLISHED.clear()
    rep, block = F.for_page(recipe, "papers/planted.html", "papers/planted-versions.json", receipts, current=current, date=DAY)
    body = f'<article class="essay"><div class="essay-body"><div class="wrap essay-col">{block}</div></div></article>'
    return rep, build.page("papers/planted.html", "Planted", body, "planted")


def cases():
    fails = []

    def need(ok, what):
        if not ok:
            fails.append(what)

    with tempfile.TemporaryDirectory() as t:
        root = Path(t)
        # 1. an instrument with a newer version: the notice, with names, both versions, the meaning and the command
        recipe, cur = plant(root / "a", {"alpha": "0.10.0", "beta": "1.2.3"}, {"alpha": "0.9.0", "beta": "1.2.3"})
        rep, html_ = build_page(recipe, cur)
        need('data-versions="newer"' in html_, "stale: no notice on the page")
        need("Instruments changed since these receipts were made." in html_, "stale: notice heading missing")
        need("<code>alpha</code>: the recipe used 0.9.0; the repository now has 0.10.0." in html_, "stale: alpha's versions not shown")
        need("<code>beta</code>" not in html_, "stale: an unchanged instrument is listed")
        need("That does not mean the numbers on this page are wrong" in html_, "stale: notice overclaims (says nothing about what newer means)")
        need("for i in alpha beta@1.2.3; do invntr registry install $i; done" in html_, "stale: replay command does not install alpha unpinned and beta pinned")
        need("invntr recipe run" in html_ and "--admit" in html_, "stale: replay command missing")
        need("3 February 2031" in html_, "stale: build date missing")
        need('href="planted-versions.json"' in html_, "stale: no link to the versions file")
        need(F.PUBLISHED.get("papers/planted-versions.json") == rep, "stale: versions file not registered for the build")
        need([r["status"] for r in rep["instruments"]] == ["newer", "current"] and rep["receipts_current"] is False, "stale: wrong report")
        # 2. versions match: the 'current' line, no notice
        recipe, cur = plant(root / "b", {"alpha": "0.9.0", "beta": "1.2.3"}, {"alpha": "0.9.0", "beta": "1.2.3"})
        rep, html_ = build_page(recipe, cur)
        need('data-versions="current"' in html_ and 'data-versions="newer"' not in html_, "current: notice shown although versions match")
        need("Instruments changed since" not in html_, "current: notice text shown")
        need("Receipts current as of 3 February 2031, when this site was built" in html_, "current: no 'current as of' line")
        need(rep["receipts_current"] is True, "current: report says not current")
        # 3. numbers, not text: 0.9.0 -> 0.10.0 is newer, 0.10.0 -> 0.9.0 is not; a removed instrument is named
        need(F.status("0.9.0", "0.10.0") == "newer" and F.status("0.10.0", "0.9.0") == "older" and F.status("1.0", "1.0.0") == "current",
             "version order is compared as text")
        recipe, cur = plant(root / "c", {"alpha": "0.9.0"}, {"alpha": "0.9.0", "gamma": "0.1.0"})
        rep, html_ = build_page(recipe, cur)
        need("<code>gamma</code>: the recipe used 0.1.0; the repository no longer has this instrument." in html_, "missing instrument not named")
        need("gamma@0.1.0" in rep["replay"], "missing instrument not kept pinned in the command")
        # 4. what stops the build
        recipe, cur = plant(root / "d", {"alpha": "0.9.0"}, {"alpha": "0.9.0"}, runs=["alpha", "delta"])
        try:
            build_page(recipe, cur)
            fails.append("a recipe that runs an unpinned instrument was accepted")
        except ValueError:
            pass
        recipe, cur = plant(root / "e", {"alpha": "0.9.0"}, {"alpha": "0.9.0"})
        try:
            build_page(recipe, cur, receipts={"r0001": {"instrument": "alpha", "version": "0.8.0"}})
            fails.append("a receipt made with another version than the recipe pins was accepted")
        except ValueError:
            pass
        # 5. ledgers: none kept is said plainly; check.py fails a page with neither
        import papers as P
        import check
        saved = P.PAPERS_DIR
        try:
            P.PAPERS_DIR = root / "papers"
            (P.PAPERS_DIR / "planted").mkdir(parents=True)
            none = P.findings_ledger("papers/planted.html", "planted", 9, {})
            need('id="findings-ledger" data-ledger="none"' in none and "No findings ledger was kept for this paper" in none,
                 "ledger: a paper without one does not say so")
            dist = root / "dist" / "papers"
            dist.mkdir(parents=True)
            need(check.ledger_problems(f"<p>x</p>{none}<h2>The takeaway</h2>", "planted.html", dist) == [], "ledger: check.py fails the 'none kept' page")
            need(check.ledger_problems("<h2>1. Text</h2><p>No ledger here.</p>", "planted.html", dist) != [], "ledger: check.py passes a page with neither")
            led = {"format": "invntr-ledger-1", "verdicts": None, "how": "the first draft",
                   "source": {"rows": 2, "written": "2026-12-09", "beyond_table": "notes"},
                   "findings": [{"n": "1", "finding": "A", "verdict": "CORROBORATED", "reason": "x"},
                                {"n": "2", "finding": "B", "verdict": "**REFUTED**", "reason": "`y` \\| z, *only* 2*3"}]}
            (P.PAPERS_DIR / "planted" / "ledger.json").write_text(json.dumps(led))
            kept = P.findings_ledger("papers/planted.html", "planted", 9, {})
            (dist / "planted-ledger.json").write_text(json.dumps(led))
            need(check.ledger_problems(kept + "<h2>The takeaway</h2>", "planted.html", dist) == [], "ledger: check.py fails a kept ledger")
            need("<strong>REFUTED</strong>" in kept and "<code>y</code> | z, <em>only</em> 2*3" in kept, "ledger: report Markdown not shown as written")
            (dist / "planted-ledger.json").unlink()
            need(check.ledger_problems(kept, "planted.html", dist) != [], "ledger: check.py passes a page whose ledger file is missing")
            # 6. a ledger made from a published report must list the report's corrections, each shown with its status
            led2 = dict(led, source=dict(led["source"], published_as="stage2-report.md"))
            need(P.corrections_problems(led2) != [], "corrections: a published report without a corrections list passes")
            (P.PAPERS_DIR / "planted" / "ledger.json").write_text(json.dumps(led2))
            try:
                P.findings_ledger("papers/planted.html", "planted", 9, {})
                fails.append("corrections: the build accepted a published report without a corrections list")
            except AssertionError:
                pass
            (dist / "planted-ledger.json").write_text(json.dumps(led2))
            need(check.ledger_problems(kept + "<h2>The takeaway</h2>", "planted.html", dist) != [],
                 "corrections: check.py passes a page whose published report has no corrections list")
            led3 = dict(led2, corrections_note="Our list.", corrections=[
                {"id": "Must fix 1", "item": "Drop the lag.", "status": "fixed on 11 December 2026", "what": "Dropped."},
                {"id": "Minor 2", "item": "Say classically.", "status": "applied before 11 December 2026"}])
            (P.PAPERS_DIR / "planted" / "ledger.json").write_text(json.dumps(led3))
            (dist / "planted-ledger.json").write_text(json.dumps(led3))
            kept3 = P.findings_ledger("papers/planted.html", "planted", 9, {})
            need(check.ledger_problems(kept3 + "<h2>The takeaway</h2>", "planted.html", dist) == [], "corrections: check.py fails a full corrections list")
            need("of the 2 corrections and guardrails taken from it, 1 was applied before 11 December 2026 and 1 was fixed on 11 December 2026" in kept3,
                 "corrections: the page does not count what was applied")
            need("written or corrected after that report" not in kept3, "corrections: the old vague sentence is still shown")
            hid = kept3.replace('<li data-correction="Minor 2"', '<li data-hidden="Minor 2"', 1)
            need(check.ledger_problems(hid + "<h2>The takeaway</h2>", "planted.html", dist) != [], "corrections: check.py passes a page that hides a correction")
            bad = dict(led3, corrections=[dict(led3["corrections"][0], status="done")])
            need(P.corrections_problems(bad) != [], "corrections: an unknown status passes")
            bad = dict(led3, corrections=[{"id": "Must fix 1", "item": "Drop the lag.", "status": "fixed on 11 December 2026"}])
            need(P.corrections_problems(bad) != [], "corrections: a fix that does not say what changed passes")
        finally:
            P.PAPERS_DIR = saved
    F.PUBLISHED.clear()
    return fails


if __name__ == "__main__":
    f = cases()
    for x in f:
        print("FAIL", x)
    print(f"{len(f)} planted-case failures")
    sys.exit(1 if f else 0)
