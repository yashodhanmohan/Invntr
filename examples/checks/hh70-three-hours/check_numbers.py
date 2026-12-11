"""Check every number on the HH70 claim-check page against its receipt or its source.

    python3 check_numbers.py [path/to/hh70-scoping.md]

Rebuilds the page body with markers (site/checks.py, MARK = True) and checks:
  N  a computed number: read back from the text and compared with the receipt value (within its rounding),
     and its receipt's chip must stand in the same paragraph, list item, caption or table cell;
  F  a sourced fact: its source has a URL; with the scoping file given, its text (or the quote) is looked
     for there or in the recipe's sourced table and anything not found is listed for a human to check;
  A  an assumed or by-eye input: it must carry its label;
  I  inputs of a run: every number in the text must be one of that run's inputs;
  and the page's claims against the receipts (every best Q below 1, the profile quadrature converged, the
  transformer bound below the need, every power-balance run declaring its reactivity's temperature, the
  granted 0.8 s, the flat-profile and other labels, wording the 2026-12-11 review removed);
  D  a value of the data file; M  a number from an instrument's manifest or notes;
  C  a value the page chose (listed);
  B  the site's build date (the receipt-versions line, site/freshness.py): must be the build date.
Then every marker, chip, figure drawing, code block and the receipt data are removed and any digit left
in the page text is reported, unless it is part of a name (HH70, TRIAM-1M, Q = 1, ...).
Exit status 1 on any failure.
"""
import json
import math
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(REPO / "site"))
import checks  # noqa: E402

checks.MARK = True
d = checks.load()
pg = checks.Page(d)
page = checks.body(pg)
fails, notes = [], []

NAMES = [r"HH70", r"HH170", r"TRIAM-1M", r"ST25\(HTS\)", r"ST25-HTS", r"Q = 10?\b", r"Q &gt; 1", r"Q>1", r"\[r\d{4}\]", r"r\d{4}",
         r"D-³He", r"m\^3/s", r"hh70-three-hours", r"Nb3Sn", r"10¹⁸", r"10¹⁹", r"m³"]

# ---------------------------------------------------------------- markers
TOK = re.compile(r"⟦([NFAIDMCB])(?::([^⟧]*))?⟧(.*?)⟦/\1⟧", re.S)


def numbers_in(text):
    t = text.replace(",", "")
    out = []
    for m in re.finditer(r"(\d+(?:\.\d+)?)\s*×\s*10([⁻⁰¹²³⁴⁵⁶⁷⁸⁹]+)|10([⁻⁰¹²³⁴⁵⁶⁷⁸⁹]+)|\d+(?:\.\d+)?", t):
        if m.group(1):
            e = int(m.group(2).translate(str.maketrans("⁻⁰¹²³⁴⁵⁶⁷⁸⁹", "-0123456789")))
            out.append(float(m.group(1)) * 10 ** e)
        elif m.group(3):
            out.append(10.0 ** int(m.group(3).translate(str.maketrans("⁻⁰¹²³⁴⁵⁶⁷⁸⁹", "-0123456789"))))
        else:
            out.append(float(m.group(0)))
    return out


def flat_numbers(v):
    if isinstance(v, bool):
        return []
    if isinstance(v, (int, float)):
        return [float(v)]
    if isinstance(v, str):
        return [float(x) for x in re.findall(r"-?\d+(?:\.\d+)?(?:e-?\d+)?", v)]
    if isinstance(v, list):
        return [x for e in v for x in flat_numbers(e)]
    if isinstance(v, dict):
        return [x for e in v.values() for x in flat_numbers(e)]
    return []


def close(a, b, rel=1e-9):
    return abs(a - b) <= rel * max(abs(a), abs(b), 1e-300)


scoping = Path(sys.argv[1]).read_text() if len(sys.argv) > 1 else None
csv_text = (HERE / "hh70-three-hours.files" / "long-plasmas.csv").read_text()
blocks = re.split(r"</p>|</li>|</figcaption>|</td>|</div>", page)
counts = {k: 0 for k in "NFAIDMCB"}
assumed, chosen, unfound = [], [], []

for blk in blocks:
    chips = set(re.findall(r'data-receipt="(r\d{4})"', blk))
    for m in TOK.finditer(blk):
        kind, arg, text = m.group(1), m.group(2) or "", re.sub(r"<[^>]+>", "", m.group(3))
        counts[kind] += 1
        if kind == "N":
            rid, path, style, nsig = arg.split(":")
            nsig = int(nsig)
            v = d["receipts"][rid]["values"]
            for k in path.split("."):
                v = v[k]
            # compare in the units the reader sees, to half a unit in the last place shown
            disp_true = v * {"pct": 100.0, **checks.SCALE}.get(style, 1.0)
            disp_shown = checks.parse_shown(text, "sig") if style != "sci" else checks.parse_shown(text, "sci")
            ulp = 10 ** -nsig if style == "dp" else 10 ** (math.floor(math.log10(abs(disp_true))) - nsig + 1)
            if abs(disp_shown - disp_true) > 0.5 * ulp * (1 + 1e-9):
                fails.append(f"N {rid}:{path} shows {text!r}, receipt {v:g}")
            if checks.fmt(v, style, nsig) != text:
                fails.append(f"N {rid}:{path} shows {text!r}, the formatter gives {checks.fmt(v, style, nsig)!r}")
            if rid not in chips:
                fails.append(f"N {rid}:{path} ({text!r}) has no chip for {rid} in its block")
        elif kind == "F":
            if m.group(3).lstrip().startswith(("“", "<a href")) and "“" in m.group(3) and "<a href" not in m.group(3):
                fails.append(f"F quote without a link: {text[:80]!r}")
            if arg not in checks.SOURCES:
                fails.append(f"F unknown source {arg}")
            if scoping is not None:
                core = text.strip("“”\"")
                hay = scoping  # not the recipe's own table: that would check the table against itself
                if core not in hay and core.replace("’", "'") not in hay:
                    unfound.append((arg, core))
        elif kind == "A":
            if not re.search(r"\((assumed|read off the company’s figure|read by eye off the company’s figure)\)$", text):
                fails.append(f"A without its label: {text!r}")
            assumed.append(text)
        elif kind == "I":
            ins = flat_numbers(d["receipts"][arg]["inputs"])
            for x in numbers_in(text):
                if not any(close(x, y, 1e-12) for y in ins):
                    fails.append(f"I {arg}: {x:g} in {text!r} is not an input of the run")
        elif kind == "D":
            v = d
            for k in arg.split("."):
                v = v[k]
            if str(v) != text.replace(",", "") and str(v) != text:
                fails.append(f"D {arg}: shows {text!r}, data {v!r}")
        elif kind == "M":
            notes = REPO / "instruments" / arg / "NOTES.md"
            src = (REPO / "instruments" / arg / "instrument.json").read_text() + (notes.read_text() if notes.is_file() else "")
            if re.fullmatch(r"\d+\.\d+\.\d+", text):  # a version (x.y.z): the manifest's own version, exactly
                if json.loads((REPO / "instruments" / arg / "instrument.json").read_text()).get("version") != text:
                    fails.append(f"M {arg}: version {text} is not its manifest's version")
                continue
            for x in numbers_in(text):
                if not re.search(rf"(?<![\d.]){re.escape(f'{x:g}')}(?![\d])", src):
                    fails.append(f"M {arg}: {x:g} not found in its manifest or notes")
        elif kind == "C":
            chosen.append(text)
        elif kind == "B":
            import freshness
            if text != freshness.say_date(freshness.build_date()):
                fails.append(f"B: shows {text!r}, the site's build date is {freshness.say_date(freshness.build_date())!r}")

# ---------------------------------------------------------------- the page's claims against the receipts
def val(label, path):
    x = d["receipts"][d["labels"][label]]["values"]
    for k in path.split("."):
        x = x[k]
    return x


def need(ok, what):
    if not ok:
        fails.append(f"claim: {what}")


rec = json.loads((HERE / "hh70-three-hours.json").read_text())
titles = {s["title"] for s in rec["steps"]}
# Every power-balance point run declares the temperature its reactivity came from, and the pairing is plausible.
for lab in ("hyp_18", "hyp_19", "need_15", "gen_18", "gen_19", "iter"):
    rc = d["receipts"][d["labels"][lab]]
    need("reactivity_temperature_K" in rc["inputs"], f"{lab} declares reactivity_temperature_K")
    need(rc["values"].get("reactivity_plausible") is True, f"{lab} reactivity plausible")
need(len(d["receipts"][d["labels"]["pb_scan"]]["inputs"].get("scan_reactivity_temperature_K", [])) == len(d["receipts"][d["labels"]["pb_scan"]]["inputs"]["scan_temperature_keV"]),
     "pb_scan declares a temperature for every reactivity")
# "Still short of break-even": every best gain with perfect confinement is below 1, flat and with profiles.
for lab, path in (("hyp_18", "Q_ceiling_perfect_confinement"), ("hyp_19", "Q_ceiling_perfect_confinement"), ("pf_par_Q", "y"), ("pf_pk_Q", "y")):
    need(val(lab, path) < 1, f"{lab} best Q below 1")
# "The flat numbers are the low end": both profiles raise fusion; their quadrature agrees at 8 and 6 nodes.
for key in ("par", "pk"):
    f8, f6 = val(f"pf_{key}8_F", "y"), val(f"pf_{key}6_F", "y")
    need(f8 > 1, f"pf_{key} raises fusion above the flat case")
    need(abs(f8 / f6 - 1) < 1e-6, f"pf_{key}: 8-node and 6-node quadrature agree to 1e-6 ({f8 / f6 - 1:.1e})")
    need(val(f"pf_{key}_brems", "y") > 1, f"pf_{key}: bremsstrahlung still exceeds fusion")
# "No coil set in this machine could have supplied it."
need(val("cs_flux", "y") < val("disc_flux", "y") < val("flux_min", "flux_total_Vs"), "solenoid < disc bound < least flux needed")
need(close(val("flux_min", "flux_total_Vs"), val("diffusion", "stats.flux_total_Vs.min"), 1e-12), "flux_min is the sweep's least-demanding case")
need(val("flux_ratio", "y") > 1, "flux ratio above 1")
# The confinement time granted is JET's tau_E* from Wurzel & Hsu Table VI (0.8 s), in every run that grants it.
for lab in ("hyp_18", "hyp_19", "gen_18", "gen_19"):
    need(d["receipts"][d["labels"][lab]]["inputs"]["energy_confinement_time_s"] == 0.8, f"{lab} grants tau_E = 0.8 s")
# Labels: the flat-profile assumption is named in the recipe's note and in the titles of the runs that rest on it.
need("flat temperature and density" in rec["note"], "recipe note names the flat-profile assumption")
for lab in ("hyp_18", "hyp_19", "ratio_brems"):
    need("flat temperature and density (assumed)" in d["receipts"][d["labels"][lab]]["title"], f"{lab} title names the flat-profile assumption")
need(all("assumed" in d["receipts"][d["labels"][l]]["title"] for l in d["labels"] if l.startswith("pf_")), "every profile run's title says assumed")
need(any("0.9 keV everywhere (assumed)" in t for t in assumed), "the page labels 0.9 keV everywhere as assumed")
need(any("0.8 s (assumed)" in t for t in assumed), "the page labels the granted 0.8 s as assumed")
# Wording the review asked to remove must not come back.
plain = re.sub(r"<[^>]+>", " ", TOK.sub(lambda m: m.group(3), page))
for bad in ("That hypothetical is generous to HH70.", "will work only once they are listed", "not in the Invntr registry yet",
            "longer than every value", "What three hours does prove", "Headlines called it", "The next day, a post",
            "Two of the company’s own sentences need a qualifier", "reacts 32 times more slowly", "hints at ordinary hydrogen",
            "a design value of", "Real engineering, not fusion power"):
    need(bad not in plain, f"removed wording is back: {bad!r}")
for good in ("says it held a plasma", "If the run is as reported", "What three hours shows, if the numbers are as reported",
             "by the company’s account", "at least", "waiting for outside checks"):
    need(good in plain, f"required wording missing: {good!r}")

# ---------------------------------------------------------------- what is left
rest = TOK.sub(" ", page)
rest = re.sub(r"<script.*?</script>", " ", rest, flags=re.S)
rest = re.sub(r"<svg.*?</svg>", " ", rest, flags=re.S)
rest = re.sub(r"<pre.*?</pre>", " ", rest, flags=re.S)
rest = re.sub(r'<div class="paper-fig-head">.*?</div>', " ", rest, flags=re.S)
rest = re.sub(r'<aside class="rdrawer".*?</aside>', " ", rest, flags=re.S)
rest = re.sub(r"<button[^>]*>.*?</button>", " ", rest, flags=re.S)
rest = re.sub(r"<[^>]+>", " ", rest)
for nm in NAMES:
    rest = re.sub(nm, " ", rest)
for m in re.finditer(r"[^.!?\n]*\d[^.!?\n]*", rest):
    s = m.group(0).strip()
    if re.search(r"\d", s):
        fails.append(f"unexplained digit: {s[:160]!r}")

print(f"markers: {counts['N']} computed numbers, {counts['F']} sourced facts, {counts['A']} assumed/by-eye inputs, "
      f"{counts['I']} run inputs, {counts['D']} data values, {counts['M']} manifest facts, {counts['C']} chosen values, "
      f"{counts['B']} build dates")
print("assumed or by-eye inputs, as labelled on the page:")
for t in assumed:
    print("  -", t)
print("chosen by the page:", chosen)
if scoping is not None:
    print(f"sourced facts not found word for word in the scoping file ({len(unfound)}): check by hand")
    for src, t in unfound:
        print(f"  - [{src}] {t}")
for f_ in fails:
    print("FAIL", f_)
print(f"{len(fails)} failures")
sys.exit(1 if fails else 0)
