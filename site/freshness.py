"""Which instrument versions stand behind a page's receipts, and whether this repository now has newer ones.

A paper page or claim check embeds receipts made once, with the instrument versions its recipe pins
(the recipe's top-level "instruments" map; its steps carry no version). At site build, each pin is
compared with the version in this repository's instruments/<name>/instrument.json. A newer version
there means the receipts have not been run with it, not that their numbers are wrong. The page then
shows which instruments, the two versions and the command to run the recipe again; otherwise it says
its receipts are current as of the build date. Each page also gets the list as JSON beside it.

The build date comes from INVNTR_SITE_DATE (YYYY-MM-DD) when set, else today, so a rebuild can be
made byte-identical (site/check.py passes the first build's date to its rebuild). No network calls.
"""
import datetime
import html
import json
import os
import re
from pathlib import Path

E = html.escape
SITE = Path(__file__).resolve().parent
REPO = SITE.parent
FORMAT = "invntr-receipt-versions-1"
CLONE = "https://github.com/yashodhanmohan/invntr"

# Above every block of replay commands. Not a comment inside the block: an interactive zsh (the Mac's default shell) does
# not read `#` as a comment, so a pasted "... | sh   # needs Rust (rustup) ..." fails before anything runs.
RUST_NOTE = "<figcaption>The installs need Rust (rustup): each instrument is built from source on your machine.</figcaption>"

# dist path -> report, filled while pages are built; build.py writes each as JSON beside its page
PUBLISHED = {}


def build_date():
    v = os.environ.get("INVNTR_SITE_DATE")
    return datetime.date.fromisoformat(v) if v else datetime.date.today()


def say_date(d):
    return f"{d.day} {d.strftime('%B')} {d.year}"


def current_versions(instruments_dir=None):
    """name -> version for every instrument folder in the repository (or the folder given)."""
    root = Path(instruments_dir) if instruments_dir else REPO / "instruments"
    out = {}
    for p in sorted(root.glob("*/instrument.json")):
        m = json.loads(p.read_text())
        out[m.get("name") or p.parent.name] = m["version"]
    return out


def recipe_pins(recipe):
    """The versions a recipe was made with. Every step that runs an instrument must name a pinned one."""
    pins = dict(recipe.get("instruments") or {})
    unpinned = sorted({s["instrument"] for s in recipe.get("steps", []) if s.get("instrument") and s["instrument"] not in pins})
    if unpinned:
        raise ValueError(f"recipe {recipe.get('name')!r} runs instruments it does not pin: {unpinned}")
    return pins


def vkey(v):
    """A dotted version as numbers (0.10.0 > 0.9.0); None when it is not plain numbers."""
    return tuple(int(x) for x in v.split(".")) if re.fullmatch(r"\d+(\.\d+)*", v or "") else None


def status(used, current):
    if current is None:
        return "missing"
    if used == current:
        return "current"
    a, b = vkey(used), vkey(current)
    if a is None or b is None:
        return "differs"
    n = max(len(a), len(b))
    a, b = a + (0,) * (n - len(a)), b + (0,) * (n - len(b))
    return "newer" if b > a else ("older" if b < a else "current")


def assess(recipe_path, page, current, date, receipts=None):
    """The report for one page: each pinned instrument, the version its receipts used and the one in the repository.
    `receipts` (the page's embedded receipts) are cross-checked: a run of a pinned instrument must show the pinned version."""
    recipe_path = Path(recipe_path)
    recipe = json.loads(recipe_path.read_text())
    pins = recipe_pins(recipe)
    for rid, r in (receipts or {}).items():
        name, ver = r.get("instrument"), r.get("version")
        if name in pins and ver is not None and ver != pins[name]:
            raise ValueError(f"{page}: receipt {rid} ran {name} {ver}, but the recipe pins {pins[name]}")
    rows = [{"name": n, "recipe_version": pins[n], "repository_version": current.get(n), "status": status(pins[n], current.get(n))}
            for n in sorted(pins)]
    try:
        rel = recipe_path.resolve().relative_to(REPO).as_posix()
    except ValueError:
        rel = recipe_path.name
    stale = [r for r in rows if r["status"] != "current"]
    return {
        "format": FORMAT,
        "page": page,
        "recipe": rel,
        "built": date.isoformat(),
        "meaning": ("recipe_version is the version each instrument had when the recipe behind this page's receipts was made "
                    "(the recipe's pins); repository_version is the version in the repository when the site was built. A newer "
                    "version means the receipts were not made with it, not that the page's numbers are wrong."),
        "receipts_current": not stale,
        "instruments": rows,
        "replay": replay_command(rel, rows),
    }


def replay_command(recipe_rel, rows):
    """Install the pinned versions, except that an instrument with a newer version here is installed unpinned
    (the newest the registry has), then run the recipe; the lab reports every step that agrees or differs."""
    pins = " ".join(r["name"] if r["status"] == "newer" else f"{r['name']}@{r['recipe_version']}" for r in rows)
    return (f"curl -fsSL https://invntr.dev/install.sh | sh\n"
            f"export PATH=\"$HOME/.local/bin:$PATH\"\n"
            f"git clone --depth 1 {CLONE}\n"
            f"mkdir lab && cd lab && invntr init\n"
            f"for i in {pins}; do invntr registry install $i; done\n"
            f"invntr recipe run \"$PWD/../invntr/{recipe_rel}\" --admit")


def notice(rep, href, mark=None, notes=None):
    """The block a page shows. `mark` may wrap values for a page's own number checker:
    {"used": f(name, text), "current": f(name, text), "date": f(text)}; each returns HTML.
    `notes`: {name: (version, HTML)} for a newer version that has been run on the recipe and recorded elsewhere on the
    page (a ledger's later finding); shown on that instrument's line only while the repository has that very version."""
    notes = {n: h for n, (v, h) in (notes or {}).items()
             if any(r["name"] == n and r["status"] == "newer" and r["repository_version"] == v for r in rep["instruments"])}
    mk = mark or {}
    used = mk.get("used") or (lambda n, t: E(t))
    cur = mk.get("current") or (lambda n, t: E(t))
    day = (mk.get("date") or E)(say_date(datetime.date.fromisoformat(rep["built"])))
    link = f'<a href="{E(href)}">{E(href.rsplit("/", 1)[-1])}</a>'
    if rep["receipts_current"]:
        return (f'<p class="fine" id="receipt-versions" data-versions="current">Receipts current as of {day}, when this site was built: '
                f"no instrument in the recipe behind them has a newer version in the repository. The versions as data: {link}.</p>")
    items = []
    for r in rep["instruments"]:
        n, s = r["name"], r["status"]
        if s == "current":
            continue
        if s == "missing":
            items.append(f"<li><code>{E(n)}</code>: the recipe used {used(n, r['recipe_version'])}; the repository no longer has this instrument.</li>")
        elif s == "newer":
            note = f" {notes[n]}" if n in notes else ""
            items.append(f"<li><code>{E(n)}</code>: the recipe used {used(n, r['recipe_version'])}; the repository now has {cur(n, r['repository_version'])}.{note}</li>")
        else:
            items.append(f"<li><code>{E(n)}</code>: the recipe used {used(n, r['recipe_version'])}; the repository has {cur(n, r['repository_version'])}, which is not newer.</li>")
    return f"""<div class="paper-note-strip" id="receipt-versions" data-versions="newer">
      <p><strong>Newer instrument versions in the repository.</strong> The receipts on this page were made with the instrument versions below, and the repository now has newer ones. The receipts do not show those versions{" (a line below says where one of them was tried)" if notes else ""}. That does not mean the numbers on this page are wrong; it means the receipts are not evidence for the newer versions. Checked when this site was built, on {day}.</p>
      <ul class="essay-list">{''.join(items)}</ul>
      <p>To run the recipe again with the newest versions the registry has, and see which readings still agree, run the commands below. A version that is in the repository but not yet released is not on the registry until it is. The list as data: {link}.</p>
      <figure class="code" data-copy="shell">{RUST_NOTE}<pre><code><!--email_off-->{E(rep['replay'])}<!--/email_off--></code></pre><button type="button" class="copy">Copy</button></figure>
    </div>"""


def for_page(recipe_path, page, json_dist_path, receipts=None, mark=None, current=None, date=None, notes=None):
    """Assess one page against the repository, remember its JSON for build.py, return (report, notice HTML).
    `json_dist_path` is relative to site/dist; the notice links it relative to the page."""
    rep = assess(recipe_path, page, current if current is not None else current_versions(), date or build_date(), receipts)
    PUBLISHED[json_dist_path] = rep
    page_dir = page.rsplit("/", 1)[0] if "/" in page else ""
    href = json_dist_path[len(page_dir) + 1:] if page_dir and json_dist_path.startswith(page_dir + "/") else json_dist_path
    return rep, notice(rep, href, mark, notes)


def dump(rep):
    return json.dumps(rep, indent=1, ensure_ascii=False) + "\n"
