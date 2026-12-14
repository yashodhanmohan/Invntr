"""Claim checks: a public claim held up against checked runs (invntr.dev/checks/).

The first is HH70's "11,339 s at 10 million degrees" (8 December 2026). Every computed number on the
page is formatted here from a receipt in site/data/checks/<slug>.json (made by the recipe's replay,
examples/checks/<slug>/make_check.py) and carries that receipt's chip; every quoted fact links to its
source. `check_numbers.py` (next to the recipe) rebuilds the page with markers and checks both.
"""
import html
import json
import math
from pathlib import Path

import papers as P

from freshness import RUST_NOTE

E = html.escape
SITE = Path(__file__).resolve().parent
SLUG = "hh70-three-hours"
MARK = False  # set by check_numbers.py: wrap every number and fact in markers it can check

SOURCES = {
    "es_cn": "https://energysingularity.cn/news/index.php/2026/12/08/洪荒70实现千万度、超万秒等离子体稳态运行/",
    "es_en": "https://energysingularity.cn/en/news/index.php/2026/12/08/hh70-achieves-steady-state-plasma-operation-at-10-million-degrees-celsius-for-more-than-10000-seconds/",
    "es_fig": "https://energysingularity.cn/news/wp-content/uploads/2026/12/图片2-1024x387.png",
    "jiemian": "https://www.jiemian.com/article/15425888.html",
    "sina": "https://finance.sina.cn/stock/jdts/2026-04-01/detail-inhsyfuw2694105.d.html",
    "news010": "https://energysingularity.cn/news/news-010.html",
    "news025": "https://energysingularity.cn/news/news-025.html",
    "news017": "https://energysingularity.cn/news/news-017.html",
    "x_post1": "https://x.com/kimmonismus/status/2130588679722700947",
    "x_post2": "https://x.com/Dragonmaurizio/status/2130688473212318007",
    "x_sober": "https://x.com/martinvars/status/2130636243910135840",
    "gizmodo": "https://gizmodo.com/it-took-10534-tries-but-a-chinese-fusion-reactor-just-kept-plasma-stable-for-3-hours-2000851001",
    "eastmoney": "https://finance.eastmoney.com/a/202612103951715821.html",
    "guancha": "https://www.guancha.cn/ChanJing/2026_12_08_911612.shtml",
    "evworld": "https://www.evworld.com/article.php?id=853&slug=a-fusion-record-worth-noting-and-worth-questioning",
    "triam02": "https://www-pub.iaea.org/MTCD/Publications/PDF/csp_019c/pdf/exp4_07.pdf",
    "triam04": "https://conferences.iaea.org/event/98/contributions/11609/attachments/6329/7713/EXP4-49.pdf",
    "triam_arxiv": "https://arxiv.org/abs/physics/0410232",
    "quest": "https://www.nifs.ac.jp/report/annrep17/pdf/061.pdf",
    "sykes": "https://doi.org/10.1088/1741-4326/aa8c8d",
    "te_about": "https://tokamakenergy.com/about-us/",
    "west": "https://www.cea.fr/english/Pages/News/nuclear-fusion-west-beats-the-world-record-for-plasma-duration.aspx",
    "east": "https://conferences.iaea.org/event/392/papers/35587/files/13985-EAST%20Oveview_2025IAEAManus_XG_v3.pdf",
    "iter": "https://www-pub.iaea.org/MTCD/Publications/PDF/ITER-EDA-DS-24.pdf",
    "wurzel": "https://arxiv.org/abs/2105.10954",
    "wurzel_t3": "https://arxiv.org/abs/2105.10954",
    "fitz": "https://doi.org/10.1088/1741-4326/ae1308",
    "devices": "https://energysingularity.cn/devices.html",
}

C_HH, C_OTHER = "var(--act, #7C2D32)", "#2F6E72"
SUP = str.maketrans("-0123456789", "⁻⁰¹²³⁴⁵⁶⁷⁸⁹")


def load():
    return json.loads((SITE / "data" / "checks" / f"{SLUG}.json").read_text())


# ------------------------------------------------------------------ number formatting (also used by check_numbers.py)

# Shown in another unit: kelvin -> million kelvin, W -> kW, MW -> mW, MW -> W.
SCALE = {"mega": 1e-6, "kilo": 1e-3, "MW_mW": 1e9, "MW_W": 1e6}


def round_sig(x, sig):
    if x == 0:
        return 0.0
    return round(x, sig - 1 - int(math.floor(math.log10(abs(x)))))


def fmt(x, style, arg=2):
    """style: sci (a × 10ⁿ, arg significant figures), sig (plain, arg s.f., thousands grouped),
    dp (arg decimal places), pct (x as a percentage, arg s.f.), mega (x / 1e6, arg s.f.)."""
    if style == "sci":
        e = int(math.floor(math.log10(abs(x))))
        m = round_sig(x / 10 ** e, arg)
        if abs(m) >= 10:
            m, e = m / 10, e + 1
        return f"{m:.{arg - 1}f} × 10{str(e).translate(SUP)}"
    if style == "sig":
        v = round_sig(x, arg)
        if abs(v) >= 1000 or v == int(v):
            return f"{int(round(v)):,}"
        dec = max(0, arg - 1 - int(math.floor(math.log10(abs(v)))))
        return f"{v:.{dec}f}"
    if style == "dp":
        return f"{x:.{arg}f}"
    if style == "pct":
        return fmt(x * 100, "sig", arg) + " %"
    if style in SCALE:
        return fmt(x * SCALE[style], "sig", arg)
    raise ValueError(style)


def parse_shown(text, style):
    """The number a reader sees, read back (for the check script)."""
    t = text.replace(",", "").replace(" %", "").replace("−", "-")
    if "× 10" in t:
        m, e = t.split("× 10")
        e = e.translate(str.maketrans("⁻⁰¹²³⁴⁵⁶⁷⁸⁹", "-0123456789"))
        v = float(m) * 10 ** int(e)
    else:
        v = float(t)
    if style == "pct":
        v /= 100
    if style in SCALE:
        v /= SCALE[style]
    return v


class Page:
    """Formats receipt values and facts for one page, and remembers what it showed."""

    def __init__(self, d):
        self.d = d
        self.R = d["receipts"]
        self.L = d["labels"]
        self.linked = set()
        self.shown = []

    def rid(self, label):
        return self.L[label]

    def chip(self, label):
        return P.chip(self.L[label], self.R)

    def val(self, label, path):
        v = self.R[self.L[label]]["values"]
        for k in path.split("."):
            v = v[k]
        return v

    def n(self, label, path, style="sig", arg=2, chip=True):
        x = self.val(label, path)
        s = fmt(x, style, arg)
        self.shown.append({"label": label, "rid": self.L[label], "path": path, "style": style, "arg": arg, "shown": s, "value": x})
        out = f"⟦N:{self.L[label]}:{path}:{style}:{arg}⟧{s}⟦/N⟧" if MARK else s
        return out + (" " + self.chip(label) if chip else "")

    def f(self, text, src, quote=False, link=False):
        """A fact from a source: linked the first time that source is used on the page (or when asked)."""
        url = SOURCES[src]
        inner = f"“{E(text)}”" if quote else E(text)
        if src not in self.linked or link or quote:
            self.linked.add(src)
            inner = f'<a href="{E(url)}">{inner}</a>'
        return f"⟦F:{src}⟧{inner}⟦/F⟧" if MARK else inner

    def sec(self):
        """A new section: each source is linked again at its first use in it."""
        self.linked = set()
        return ""

    def fx(self, text, src):
        """A repeat of a sourced fact, marked but not linked again."""
        return f"⟦F:{src}⟧{E(text)}⟦/F⟧" if MARK else E(text)

    def i(self, label, text):
        """Text that states inputs of a run (the checker finds each number in that run's inputs)."""
        return f"⟦I:{self.L[label]}⟧{E(text)}⟦/I⟧" if MARK else E(text)

    def dd(self, path, text=None):
        """A value from the data file itself (replay counts); text defaults to the value."""
        v = self.d
        for k in path.split("."):
            v = v[k]
        t = text if text is not None else (f"{v:,}" if isinstance(v, int) else str(v))
        return f"⟦D:{path}⟧{E(t)}⟦/D⟧" if MARK else E(t)

    def m(self, inst, text):
        """A fact from an instrument's own manifest or notes (the checker finds each number there)."""
        return f"⟦M:{inst}⟧{E(text)}⟦/M⟧" if MARK else E(text)

    def ch(self, text):
        """A value this page chose (a band, an axis): stated as a choice; listed by the checker."""
        return f"⟦C⟧{E(text)}⟦/C⟧" if MARK else E(text)

    def a(self, text, kind):
        """An input that is assumed or read by eye, labelled where it is used."""
        tag = {"assumed": "assumed", "fig": "read off the company’s figure", "eye": "read by eye off the company’s figure"}[kind]
        s = f"{E(text)} ({tag})"
        return f"⟦A:{kind}⟧{s}⟦/A⟧" if MARK else s


# ------------------------------------------------------------------ figures

def svg_reactivity(pg):
    """D-T reactivity against ion temperature on log axes, from the scan runs; D-D (both branches) from the six named runs."""
    w, h = 760, 400
    pl, pr, pt, pb = 70, 24, 46, 52
    pw, ph = w - pl - pr, h - pt - pb
    x0, x1, y0, y1 = math.log10(0.5), math.log10(100), -30.0, -21.0

    def sx(t): return pl + (math.log10(t) - x0) / (x1 - x0) * pw
    def sy(s): return pt + ph - (math.log10(s) - y0) / (y1 - y0) * ph
    pts = sorted((pg.R[r]["inputs"]["ion_temperature_keV"], pg.R[r]["values"]["sigmav_m3_s_DT"])
                 for lab, r in pg.L.items() if lab.startswith("sc_"))
    dd = sorted((pg.R[pg.L[l]]["inputs"]["ion_temperature_keV"], pg.val(l, "sigmav_m3_s_DD_total"))
                for l in ("rx_0p9", "rx_4", "rx_8", "rx_10", "rx_15", "rx_20"))
    grid = []
    for e in range(-30, -20):
        grid.append(f'<line x1="{pl}" y1="{sy(10.0**e):.1f}" x2="{w-pr}" y2="{sy(10.0**e):.1f}" stroke="var(--line, rgba(45,24,39,0.14))"/>'
                    f'<text x="{pl-8}" y="{sy(10.0**e)+4:.1f}" text-anchor="end" class="svg-axis">10{str(e).translate(SUP)}</text>')
    for t in (0.5, 1, 2, 5, 10, 20, 50, 100):
        grid.append(f'<line x1="{sx(t):.1f}" y1="{pt+ph}" x2="{sx(t):.1f}" y2="{pt+ph+5}" stroke="var(--line-strong, rgba(45,24,39,0.4))"/>'
                    f'<text x="{sx(t):.1f}" y="{pt+ph+19}" text-anchor="middle" class="svg-axis">{t:g}</text>')
    path = "M" + " L".join(f"{sx(t):.1f},{sy(s):.1f}" for t, s in pts)
    dots = "".join(f'<circle cx="{sx(t):.1f}" cy="{sy(s):.1f}" r="3.2" fill="var(--bg, #FAF6F2)" stroke="var(--muted, #55424C)" stroke-width="1.4"/>' for t, s in dd)
    s09 = pg.val("rx_0p9", "sigmav_m3_s_DT")
    return f"""<figure class="paper-fig">
  <div class="paper-fig-head">
    <span>HOW FAST FUSION FUEL REACTS · D-T AND D-D · ION TEMPERATURE 0.5–100 keV</span>
    <span>{pg.chip('pb_scan')} {pg.chip('rx_0p9')} {pg.chip('rx_10')} {pg.chip('rx_20')}</span>
  </div>
  <div class="paper-fig-stage">
    <svg viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img" aria-labelledby="rx-t rx-d" class="paper-svg">
      <title id="rx-t">Fusion reactivity against ion temperature, log axes</title>
      <desc id="rx-d">The D-T reactivity climbs steeply from 0.5 keV and flattens past 20 keV. At 0.9 keV, the temperature HH70 reported for its electrons, it is tens of thousands of times below its value in the 10 to 20 keV band where the fusion requirement is lowest. D-D reacts more slowly still at every temperature shown.</desc>
      <rect x="{sx(10):.1f}" y="{pt}" width="{sx(20)-sx(10):.1f}" height="{ph}" fill="{C_OTHER}" opacity="0.13"/>
      <text x="{(sx(10)+sx(20))/2:.1f}" y="{pt+16}" text-anchor="middle" class="svg-ann-bold" fill="{C_OTHER}">10–20 keV</text>
      {''.join(grid)}
      <path d="{path}" fill="none" stroke="var(--ink, #10121E)" stroke-width="2"/>
      {dots}
      <line x1="{sx(0.9):.1f}" y1="{pt}" x2="{sx(0.9):.1f}" y2="{pt+ph}" stroke="{C_HH}" stroke-width="1.4" stroke-dasharray="5 4"/>
      <circle cx="{sx(0.9):.1f}" cy="{sy(s09):.1f}" r="5.5" fill="{C_HH}"/>
      <text x="{sx(0.9)+9:.1f}" y="{sy(s09)+16:.1f}" class="svg-ann-bold" fill="{C_HH}">0.9 keV</text>
      <text x="{sx(0.9)+9:.1f}" y="{sy(s09)+30:.1f}" class="svg-ann">HH70’s reported electron temperature,</text>
      <text x="{sx(0.9)+9:.1f}" y="{sy(s09)+43:.1f}" class="svg-ann">used here as if it were the ion temperature</text>
      <g transform="translate({sx(22):.1f},{sy(1e-27):.1f})">
        <line x1="0" y1="0" x2="22" y2="0" stroke="var(--ink, #10121E)" stroke-width="2"/><text x="28" y="4" class="svg-axis">D-T (deuterium-tritium)</text>
        <circle cx="11" cy="17" r="3.2" fill="var(--bg, #FAF6F2)" stroke="var(--muted, #55424C)" stroke-width="1.4"/><text x="28" y="21" class="svg-axis">D-D, both branches</text>
      </g>
      <text x="{pl + pw/2:.1f}" y="{h-10}" text-anchor="middle" class="svg-axis-lbl">Ion temperature (keV, log scale)</text>
      <text x="18" y="{pt + ph/2:.1f}" text-anchor="middle" transform="rotate(-90 18 {pt + ph/2:.1f})" class="svg-axis-lbl">Reactivity ⟨σv⟩ (m³/s, log scale)</text>
    </svg>
  </div>
  <figcaption><strong>A steep curve.</strong> Each point shows one run of <code>fusion_reactivity</code> (Bosch-Hale fit). Between {pg.ch('10 and 20 keV')}, D-T reacts {pg.n('ratio_rx_10', 'y', 'sig', 2)} to {pg.n('ratio_rx_20', 'y', 'sig', 3)} times faster than at {pg.fx('0.9 keV', 'es_cn')}. Every point sets ion temperature equal to the horizontal axis. HH70’s ion temperature remains unpublished.</figcaption>
</figure>"""


def svg_long_plasmas(pg):
    """Earlier long plasmas as horizontal bars on a log time axis, from the sourced table the recipe imports."""
    rows = sorted(pg.d["long_plasmas"], key=lambda r: float(r["seconds_for_plot"]))
    w = 760
    pl, pr, pt, rh = 196, 150, 54, 40
    h = pt + rh * len(rows) + 52
    x0, x1 = math.log10(600), math.log10(2.2e5)

    def sx(s): return pl + (math.log10(s) - x0) / (x1 - x0) * (w - pl - pr)
    ticks = [(600, "10 min"), (1800, "30 min"), (3600, "1 h"), (10800, "3 h"), (36000, "10 h"), (86400, "1 day")]
    grid = "".join(f'<line x1="{sx(s):.1f}" y1="{pt-8}" x2="{sx(s):.1f}" y2="{pt + rh*len(rows):.1f}" stroke="var(--line, rgba(45,24,39,0.14))"/>'
                   f'<text x="{sx(s):.1f}" y="{pt + rh*len(rows) + 16:.1f}" text-anchor="middle" class="svg-axis">{lbl}</text>' for s, lbl in ticks)
    bars = []
    for i, r in enumerate(rows):
        y = pt + rh * i + rh / 2
        hh = r["machine"] == "HH70"
        col = C_HH if hh else C_OTHER
        x = sx(float(r["seconds_for_plot"]))
        when = r["when"].split(" (")[0]
        bars.append(f'<text x="{pl-12}" y="{y-1:.1f}" text-anchor="end" class="svg-bar-lbl">{E(r["machine"])}</text>'
                    f'<text x="{pl-12}" y="{y+12:.1f}" text-anchor="end" class="svg-ann">{E(when)}</text>'
                    f'<rect x="{pl}" y="{y-8:.1f}" width="{x-pl:.1f}" height="16" fill="{col}" opacity="{0.95 if hh else 0.7}"/>'
                    f'<text x="{x+8:.1f}" y="{y+4:.1f}" class="svg-bar-val">{E(r["duration"])}</text>')
    return f"""<figure class="paper-fig">
  <div class="paper-fig-head">
    <span>LONG PLASMAS IN MAGNETIC-CONFINEMENT MACHINES · DURATION, LOG SCALE</span>
    <span>{pg.chip('long_plasmas')}</span>
  </div>
  <div class="paper-fig-stage">
    <svg viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img" aria-labelledby="lp-t lp-d" class="paper-svg">
      <title id="lp-t">Durations of long plasmas, as their sources state them</title>
      <desc id="lp-d">EAST and WEST ran for about twenty minutes. HH70 is reported to have run 11,339 seconds. TRIAM-1M ran 11,406 seconds and later more than 5 hours 16 minutes, QUEST 6 hours, and ST25(HTS) 29 hours, an RF discharge with no published plasma current or temperature.</desc>
      <text x="16" y="24" class="svg-kicker">EACH BAR IS ONE SOURCED ROW OF THE RECIPE’S TABLE · LABELS ARE THE DURATIONS AS STATED</text>
      <text x="16" y="40" class="svg-note">The plasmas differ widely in current, heating power and temperature: a longer bar is not a better plasma.</text>
      {grid}
      <line x1="{sx(11339):.1f}" y1="{pt-8}" x2="{sx(11339):.1f}" y2="{pt + rh*len(rows):.1f}" stroke="{C_HH}" stroke-width="1.2" stroke-dasharray="4 4"/>
      {''.join(bars)}
      <text x="{(pl + w - pr)/2:.1f}" y="{h-10}" text-anchor="middle" class="svg-axis-lbl">Duration of the plasma (log scale)</text>
    </svg>
  </div>
  <figcaption><strong>A short list of very long plasmas.</strong> Bars match the table imported by the recipe, using linked source rows above. One hour equals {pg.ch('3,600 s')}. ST25(HTS)’s {pg.fx('29 h', 'sykes')} shot was an RF hydrogen discharge with no published current or temperature. QUEST’s {pg.fx('6 hours', 'quest')} discharge carried {pg.fx('2 and 6 kA', 'quest')}.</figcaption>
</figure>"""


# ------------------------------------------------------------------ the page

def replay_code(rp):
    pins = " ".join(f"{k}@{v}" for k, v in sorted(rp["instruments"].items()))
    return (f"curl -fsSL https://invntr.dev/install.sh | sh\n"
            f"export PATH=\"$HOME/.local/bin:$PATH\"\n"
            f"git clone --depth 1 https://github.com/yashodhanmohan/invntr\n"
            f"mkdir lab && cd lab && invntr init\n"
            f"for i in {pins}; do invntr registry install $i; done\n"
            f"invntr recipe run \"$PWD/../invntr/examples/checks/{SLUG}/{rp['recipe_file']}\" --admit")


def record_table(pg):
    """Each cell's fact tagged with the source that states it: TRIAM-1M's later row takes its date and drive from arXiv
    and its duration from the QUEST paper. A row's note (what its source does not say) sits on its own line."""
    srcs = {"HH70": "es_cn", "QUEST": "quest", "ST25(HTS)": "sykes", "WEST": "west", "EAST": "east"}
    body = []
    for r in pg.d["long_plasmas"]:
        later = r["machine"] == "TRIAM-1M" and r["seconds_for_plot"] != "11406"
        src = srcs.get(r["machine"]) or ("triam04" if later else "triam02")
        when_src = "triam_arxiv" if later else src
        what = r["type"] + (", " + r["magnets"] if r["magnets"] else "")
        plasma = pg.fx(r["plasma"][:1].upper() + r["plasma"][1:], "triam_arxiv" if later else src)
        note = f"<br><span class=\"fine\">{pg.fx(r['note'], when_src if later else src)}</span>" if r["note"] else ""
        body.append(f"<tr><th>{E(r['machine'])}<br><span class=\"fine\">{pg.f(r['when'], when_src, link=later)}</span></th>"
                    f"<td>{pg.f(r['duration'], src, link=True)}</td>"
                    f"<td>{pg.fx(what, src)}. {plasma}.{note}</td></tr>")
    return f"""<div class="tablewrap"><table class="cmp">
      <thead><tr><th>Machine and when</th><th>Duration</th><th>The machine and the plasma, as the source describes them</th></tr></thead>
      <tbody>{''.join(body)}</tbody>
    </table></div>
    <p class="fine">Terms: lower hybrid current drive pushes current with radio waves. RF discharges maintain plasma using radio waves. Closed flux surfaces are nested magnetic shapes. H-mode improves confinement insulation. YBCO and REBCO are high-temperature superconductors.</p>"""


def page(page_fn):
    global_pg = Page(load())
    return page_fn(f"checks/{SLUG}.html", "Three Hours at Ten Million Degrees — Claim check — Invntr", body(global_pg),
                   "A Shanghai company says it held a plasma for three hours at about 0.9 keV. What that step shows, how far fusion power remains, and checked receipts.")


def versions_blocks(pg):
    """(top, colophon) for this check, as for the papers (site/freshness.py). Versions and the date carry markers
    for check_numbers.py: the receipts' versions are the data file's replay.instruments (checked equal to the
    recipe's pins), the repository's from each manifest, the date is the build date."""
    import freshness as F
    recipe = SITE.parent / "examples" / "checks" / SLUG / f"{SLUG}.json"
    pins = json.loads(recipe.read_text())["instruments"]
    assert pins == pg.d["replay"]["instruments"], "the data file's replay.instruments differ from the recipe's pins"
    mark = {"used": lambda n, t: pg.dd(f"replay.instruments.{n}", t), "current": lambda n, t: pg.m(n, t),
            "date": lambda t: f"⟦B⟧{E(t)}⟦/B⟧" if MARK else E(t)}
    rep, html_ = F.for_page(recipe, f"checks/{SLUG}.html", f"checks/{SLUG}-versions.json", pg.R, mark)
    from papers import VERSIONS_LINE
    return ("", html_) if rep["receipts_current"] else (VERSIONS_LINE, html_)


def body(pg):
    d, R = pg.d, pg.R
    vtop, vcol = versions_blocks(pg)
    n, f, a, c, i, ch, m, dd, fx = pg.n, pg.f, pg.a, pg.chip, pg.i, pg.ch, pg.m, pg.dd, pg.fx
    T09 = fx("0.9 keV", "es_cn")
    rp = d["replay"]
    receipts_json = json.dumps(R, separators=(",", ":"), sort_keys=True, ensure_ascii=False).replace("</", "<\\/")
    return f"""
<article class="essay">
  <header class="essay-hero"><div class="wrap essay-head-wrap">
    <p class="essay-kicker">
      <a href="../papers/index.html#claim-checks">Claim checks</a>
      <span aria-hidden="true">/</span>
      <span>Fusion · Announced {f('8 December 2026', 'es_cn')}</span>
    </p>
    <h1>Three Hours at Ten Million Degrees</h1>
    <p class="essay-dek">A Shanghai company says it held a plasma steady for more than three hours. If the run is as reported, that steps toward continuous machines. Here is what that shows and every number checked.</p>
    <div class="essay-byline">
      <div><span>Claim</span> <div>Energy Singularity’s announcement of HH70 shot {fx('10,534', 'es_cn')} ({f('Chinese', 'es_cn', link=True)} · {f('English', 'es_en')})</div></div>
      <div><span>Checked</span> <div>{dd('checked')} from public sources. Nobody at the company answered questions, and no paper exists yet.</div></div>
      <div><span>Checks</span> <div>{dd('replay.instruments_count')} compiled Rust instruments · {dd('replay.steps_agreed')}/{dd('replay.steps_replayed')} steps replayed in a fresh lab ({dd('replay.readings_agreed')} readings agree). Every computed number opens its run.</div></div>
    </div>
  </div></header>

  <div class="essay-body"><div class="wrap essay-col">

    {vtop}

    <p class="essay-drop">On {fx('8 December 2026', 'es_cn')}, Energy Singularity announced its HH70 tokamak held a plasma for {f('11,339 seconds', 'es_cn', link=True)}, {f('about 3 hours and 9 minutes', 'es_cn')}, in shot {f('10,534', 'es_cn')}. The team stated an electron temperature of {f('about 0.9 keV', 'es_cn')}, calling it {f('10 million degrees Celsius', 'es_cn')}. A keV is a plasma temperature unit; {T09} equals {n('rx_0p9', 'ion_temperature_K', 'mega', 3)} million kelvin.</p>

    <p>A <strong>tokamak</strong> is a ring-shaped magnetic bottle holding hot ionized <strong>plasma</strong> away from reactor walls. Power plants require high temperature, high density, and strong heat confinement together. HH70 builds its {f('26 magnets', 'news025')} from <strong>high-temperature superconductor</strong> (HTS) wire carrying lossless current. Its coils target {f('20 K', 'news017')}; operating magnet temperatures during this shot remain unpublished.</p>

    <p>News coverage moved faster than the data. Within two days, an X post wrote {f('Looks like the energy shortage is finally almost solved.', 'x_post1', quote=True)} online. Another post claimed it {f('uses injected D-T gas as a fuel', 'x_post2', quote=True)} too. Gizmodo called it a {f('Plasma Stability Record', 'gizmodo', quote=True)}, and Eastmoney called it a world first ({f('全球首次', 'eastmoney', quote=True)}). Calmer voices countered: {f('It’s an experimental step, not a solution to energy shortages.', 'x_sober', quote=True)}</p>

    <p>The engineering milestone is real. This page quantifies what it demonstrates. If the run is as reported, holding a plasma for hours tests continuous machine operation. True fusion power still requires vastly hotter ions, measured below.</p>

    <p><strong>In short:</strong></p>
    <ul>
    <li><strong>If the run is as reported, it was steady.</strong> Plasma current settled at least {n('diffusion', 'stats.n_tau_R_in_pulse.min', 'sig', 2)} times over, removing startup transients.</li>
    <li><strong>Temperature remains the big gap.</strong> D-T fuel with {T09} ions reacts {n('ratio_rx_10', 'y', 'sig', 2)} to {n('ratio_rx_20', 'y', 'sig', 3)} times slower than power-plant temperatures. Future machines must bridge that gap.</li>
    <li><strong>Very long plasmas stay rare.</strong> Japan’s TRIAM-1M tokamak reached {f('11,406 s (3 h 10 min)', 'triam02')} in {fx('2002', 'triam02')}. HH70 stands out for using all-HTS magnets: we found no longer current-carrying plasma in an all-HTS tokamak.</li>
    <li><strong>Company statements stayed careful.</strong> Jiemian quotes Energy Singularity saying neither duration nor temperature means energy gain ({f('都不是能量增益', 'jiemian', quote=True)}).</li>
    </ul>

    <h2>What three hours shows, if the numbers are as reported</h2>{pg.sec()}

    <p>Tokamak plasmas carry electric current, here {a('about 15 kA', 'eye')}, shaping the magnetic bottle. Most tokamaks induce current using a central transformer solenoid whose magnetic flux swing eventually runs out. Running for hours demands non-inductive current drive. By the company’s account, HH70 drives current via radio waves, matching its Jiemian quote ({f('还需以非感应方式维持等离子体电流', 'jiemian', quote=True)}).</p>

    <p>Electrical resistance causes plasma currents to relax over one <strong>current diffusion time</strong> toward the active drive profile. After thousands of diffusion times, zero startup current survives.</p>

    <p>We computed relaxation across unknown parameters: density {i('diffusion', '10¹⁸ to 10¹⁹')} m⁻³, impurity Z<sub>eff</sub> {i('diffusion', '1 to 2')}, with and without trapped-electron resistance. Published vessel sizes set minor radius {f('0.25 to 0.3 m', 'news010')} and major radius {f('0.7', 'news010')} to {f('0.75 m', 'news025')}. Assuming uniform {T09} electrons gives a diffusion time between {n('diffusion', 'stats.tau_R_s.min', 'sig', 2, chip=False)} and {n('diffusion', 'stats.tau_R_s.max', 'sig', 2)} s. Thus the {fx('11,339-second', 'es_cn')} pulse spans <strong>at least {n('diffusion', 'stats.n_tau_R_in_pulse.min', 'sig', 2, chip=False)} to {n('diffusion', 'stats.n_tau_R_in_pulse.max', 'sig', 2)}</strong> diffusion times. Our instrument uses the longest conservative definition (reference ramp limit: {f('about one fifth of the conventional resistive diffusion timescale', 'fitz', quote=True)}). If the run is as reported, current reached steady state. Cooler average plasma raises the count, while a hotter core lowers core diffusion counts.</p>

    <p>Could a transformer hold that current alone? Thermal resistance requires a <strong>loop voltage</strong> of {n('diffusion', 'stats.loop_voltage_V.min', 'sig', 1, chip=False)} to {n('diffusion', 'stats.loop_voltage_V.max', 'sig', 1)} V across three hours. Total magnetic <strong>flux</strong> swing reaches {n('diffusion', 'stats.flux_total_Vs.min', 'sig', 2, chip=False)} to {n('diffusion', 'stats.flux_total_Vs.max', 'sig', 2)} volt-seconds. HH70 magnets publish peaks up to {f('3.1 tesla', 'news017')}. Assume {a('no field inside the ring is stronger, and it swings fully from +3.1 to −3.1 tesla', 'assumed')}. A {a('0.5 m in radius', 'assumed')} solenoid gives at most {n('cs_flux', 'y', 'sig', 2)} volt-seconds, and the entire ring area yields {n('disc_flux', 'y', 'sig', 2)} volt-seconds. Our minimum thermal demand is {n('flux_min', 'flux_total_Vs', 'sig', 2)} volt-seconds, {n('flux_ratio', 'y', 'sig', 2)} times higher. <strong>At that field, no coil set could supply it thermally.</strong> Note that non-thermal fast RF electrons carry current with less resistance (not modeled). Company plots show flat post-startup solenoid current and near-zero loop voltage ({f('read off the company’s figure', 'es_fig')}).</p>

    <p>Continuous plant operation demands multi-hour runs ({f('未来的聚变电站需要连续数小时甚至更长时间的稳定运行，万秒级运行是迈向这一目标的重要一步', 'es_cn', quote=True)}). Holding non-inductive current, HTS coils, exhaust heat, and RF systems steady for three hours, by the company’s account, proves solid engineering. Because its next machine (HH170) uses all-HTS coils too ({f('全高温超导', 'devices', quote=True)}), this run validates core magnet operation.</p>

    <h2>How far it is from fusion power</h2>{pg.sec()}

    <p>Keep three plasma physics distinctions clear throughout this section.</p>
    <ul class="essay-list">
      <li><strong>Electron temperature differs from ion temperature.</strong> Nuclei (ions) fuse, not electrons. HH70 published its {T09} electron temperature only, omitting ion temperature.</li>
      <li><strong>Pulse length differs from confinement time.</strong> <strong>Energy confinement time</strong> measures heat retention, not shot duration. Long pulses still leak heat in milliseconds.</li>
      <li><strong>The shot almost certainly used no D-T fuel.</strong> Jiemian reports no D-T burning plasma ran ({f('本轮实验不涉及氘氚燃烧等离子体', 'jiemian', quote=True)}). Every D-T figure below is a <strong>hypothetical</strong> assuming {a('0.9 keV everywhere', 'assumed')} ions matching electrons. If {T09} is a spatial average above a hotter core, fusion rises sharply as shown below.</li>
    </ul>

    <p><strong>Fusion requires far hotter ions.</strong> <strong>Reactivity</strong> measures fusion rate per fuel density. D-T at {T09} gives {n('rx_0p9', 'sigmav_m3_s_DT', 'sci', 2)} m³/s. Inside the optimal {ch('10 and 20 keV')} window, D-T reacts {n('ratio_rx_10', 'y', 'sig', 2)} to {n('ratio_rx_20', 'y', 'sig', 3)} times faster. That window corresponds to {n('rx_10', 'ion_temperature_K', 'mega', 3)} to {n('rx_20', 'ion_temperature_K', 'mega', 3)} million kelvin. Pure deuterium (D-D) reacts {n('rx_0p9', 'ratio_DT_to_DD_total', 'sig', 2)} times slower at {T09}. Each {ch('1 %')} temperature change shifts reactivity by {n('rx_0p9', 'dln_sigmav_dln_T_DT', 'sig', 2)} %, yet errors cannot span tens of thousands.</p>

    {svg_reactivity(pg)}

    <p><strong>Radiation exceeds fusion power at {T09}.</strong> Deflected electrons emit X-ray <strong>bremsstrahlung</strong> losses. Even at pure {a('Z_eff = 1', 'assumed')} and {a('0.9 keV everywhere', 'assumed')} D-T, bremsstrahlung radiates {n('ratio_brems', 'y', 'sig', 3)} times more power than fusion creates. Both scale with density squared, leaving the ratio density-independent. Alpha particles retain {n('rx_0p9', 'charged_fraction_DT', 'pct', 2)} of D-T fusion heat ({m('fusion_power_balance', '3.5 of 17.6 MeV')}). Thus even zero heat leaks cap gain at <strong>Q = {n('hyp_18', 'Q_ceiling_perfect_confinement', 'sig', 1)}</strong>, unchanged at tenfold density {c('hyp_19')}. Break-even (Q = 1) requires {n('pb_scan', 'lowest_temperature_Q1_keV', 'sig', 2, chip=False)} keV, Q = 10 requires {n('pb_scan', 'lowest_temperature_Q10_keV', 'sig', 2, chip=False)} keV, and ignition requires {n('pb_scan', 'ideal_ignition_temperature_keV', 'sig', 2)} keV (published: {f('4.3 keV', 'wurzel')}).</p>

    <p><strong>Testing peaked temperature profiles.</strong> Suppose {T09} represents {a('the average over the whole volume, with the figure’s density, a line average, taken as the volume-averaged density too', 'assumed')}. Using Wurzel and Hsu profiles ({fx('their Eq. 35', 'wurzel')}) at {i('pf_par_B', '1.8 keV')} parabolic and {i('pf_pk_B', '3.6 keV')} peaked cores lifts D-T fusion by {n('pf_par8_F', 'y', 'sig', 2, chip=False)}× to {n('pf_pk8_F', 'y', 'sig', 2, chip=False)}× {c('pf_par8_F')} {c('pf_pk8_F')}. Bremsstrahlung still leads fusion by {n('pf_par_brems', 'y', 'sig', 2)}× (parabolic) and {n('pf_pk_brems', 'y', 'sig', 2)}× (peaked). Ideal confinement gain stays capped at Q = {n('pf_par_Q', 'y', 'sig', 1, chip=False)} to {n('pf_pk_Q', 'y', 'sig', 1, chip=False)} {c('pf_par_Q')} {c('pf_pk_Q')}. Conversely, if {T09} is the central peak, true fusion output drops even lower.</p>

    <p><strong>Hypothetical D-T fusion output.</strong> Assume {a('0.9 keV, everywhere', 'assumed')} ions at {a('about 10¹⁸ per cubic metre', 'eye')}. Volume equals {n('vol', 'y', 'sig', 3)} m³ from {a('a round cross-section of radius 0.3 m on a 0.75 m major radius', 'assumed')}. This D-T plasma yields {n('hyp_18', 'P_fusion_MW', 'MW_mW', 2)} mW of fusion power. The plot shows {a('about 75 kW of radio-wave power going in', 'eye')} from two {f('915 and 2450 MHz', 'es_fig')} sources. Additional ion-cyclotron heating stays omitted. RF input exceeds flat D-T fusion by {n('ratio_rf_18', 'y', 'mega', 2)} million times, or {n('pf_par_rf', 'y', 'sig', 2)}× and {n('pf_pk_rf', 'y', 'sig', 2)}× for hotter cores. At tenfold density, flat fusion reaches {n('hyp_19', 'P_fusion_MW', 'MW_W', 2)} W while RF input still exceeds it {n('ratio_rf_19', 'y', 'sig', 2)}×.</p>

    <p><strong>Power-plant triple products.</strong> Net fusion scales with density × temperature × energy confinement time. At {i('need_15', '15 keV')}, D-T needs {n('need_15', 'triple_required_Q1_keV_s_m3', 'sci', 2, chip=False)} (Q = 1), {n('need_15', 'triple_required_Q10_keV_s_m3', 'sci', 2, chip=False)} (Q = 10), and {n('need_15', 'triple_required_ignition_keV_s_m3', 'sci', 2)} keV·s/m³ for ignition. Minimum ignition occurs near {n('pb_scan', 'triple_min_ignition_temperature_keV', 'sig', 2, chip=False)} keV at {n('pb_scan', 'triple_min_ignition_keV_s_m3', 'sci', 2)} (matching {f('2.9 × 10²¹ at 14 keV', 'wurzel_t3')} in {fx('Wurzel and Hsu, Table III', 'wurzel')}). ITER targets Q = 10 at {f('8.0 keV', 'iter')}, {f('10.1 × 10¹⁹', 'iter')} m⁻³, and {f('3.7 s', 'iter')} ({fx('ITER Technical Basis, Table 4.3.1-1', 'iter')}), giving {n('iter', 'triple_product_keV_s_m3', 'sci', 2)}. Below optimal temperature at {i('iter', '8 keV')}, our simple model needs {n('iter', 'triple_required_Q10_keV_s_m3', 'sci', 2, chip=False)} (Q = 10) and {n('iter', 'triple_required_ignition_keV_s_m3', 'sci', 2, chip=False)} (ignition) {c('iter')}.</p>

    <p><strong>A generous bound.</strong> HH70 omits energy confinement time, so grant {a('an energy confinement time of 0.8 s', 'assumed')}. That matches {f('JET’s, in 1991', 'wurzel')} τ<sub>E</sub>* in {f('Wurzel and Hsu 2022, Table VI', 'wurzel', link=True)}, though ITER targets {fx('3.7 s', 'iter')}. At {T09}, zero confinement reaches break-even {c('hyp_18')}. Grant {a('15 keV ions everywhere and D-T fuel', 'assumed')} at reported density instead. That plasma still reaches only {n('gen_18', 'ratio_ignition', 'pct', 2, chip=False)} of ignition and {n('gen_18', 'ratio_Q1', 'pct', 2)} of break-even (tenfold density: {n('gen_19', 'ratio_ignition', 'pct', 2, chip=False)} and {n('gen_19', 'ratio_Q1', 'pct', 2)}). These bound an idealized ceiling, not measured HH70 performance.</p>

    <p>None of this diminishes the engineering run. HH70 tested long-pulse steady control rather than fusion power gain. Bridging from {T09} toward ignition belongs to future machines.</p>

    <h2>Where it stands among long plasmas</h2>{pg.sec()}

    <p>Media posts compared HH70 to WEST’s {f('1,337 seconds', 'west')} pulse in {fx('2025', 'west')}. Gizmodo wrote {f('The previous record, 1,337 seconds, or 22.28 minutes, was set by the French tokamak WEST in February 2025.', 'gizmodo', quote=True)} in its story. The actual long-pulse history gives clearer context.</p>

    {record_table(pg)}

    {svg_long_plasmas(pg)}

    <p><strong>What is new here.</strong> We found no longer current-carrying plasma ({a('about 15 kA', 'eye')}) in an all-HTS tokamak or commercial tokamak. Because negatives resist strict proof, read that carefully as no counter-example found.</p>

    <p><strong>Earlier long pulses.</strong> TRIAM-1M, a {fx('superconducting tokamak', 'triam02')}, ran {f('11,406 s (3 h 10 min)', 'triam02')} by {fx('2002', 'triam02')} and {f('more than 5h16min', 'triam04', quote=True)} by {f('October 2004', 'triam_arxiv')}. QUEST and ST25(HTS) also lasted longer. Both WEST ({f('2 MW', 'west')}) and EAST ({f('3.05 GJ', 'east')}) heated with megawatts. By comparison, HH70’s two RF traces inject {a('0.844 GJ', 'fig')}.</p>

    <p><strong>An open question on ST25(HTS).</strong> Commercial-first status hinges on Tokamak Energy’s {f('29 h RF discharge', 'sykes', quote=True)} in {f('June 2015', 'sykes')}, billed as {f('First HTS tokamak sustained pulse for >24 hours', 'te_about', quote=True)}. At {f('about 0.1 tesla', 'sykes')} with no published plasma current or temperature, it may have lacked closed current-carrying tokamak confinement. If so, HH70 leads current-carrying commercial pulses. Similarly, HH70’s label as first all-HTS tokamak ({f('全球首台全高温超导托卡马克', 'es_cn', quote=True)}) meets Tokamak Energy’s claim of {f('the world’s first tokamak to use exclusively high temperature superconducting magnets', 'te_about', quote=True)}.</p>

    <h2>What the company itself said</h2>{pg.sec()}

    <p>Media headlines overstated the milestone more than Energy Singularity did. On {f('9 December', 'jiemian')}, Jiemian cited the team: {f('10,000 seconds', 'jiemian')} shows steady operation, and {f('10 million degrees', 'jiemian')} is electron temperature. Neither means gain ({f('都不是能量增益', 'jiemian', quote=True)}). It confirmed zero D-T fuel ran, stated Q &gt; 1 targets its next HH170 machine ({f('Q>1是下一代装置洪荒170的目标', 'jiemian', quote=True)}), and called this campaign step one ({f('1000万摄氏度、万秒级运行是第一个实验目标', 'jiemian', quote=True)}).</p>

    <p>Two "first" sentences require clarification. First, claiming it {f('brings the steady-state operating time of superconducting tokamaks into the hour range', 'es_en', quote=True)} overlooks TRIAM-1M’s multi-hour runs in {fx('2002', 'triam02')}. Second, its commercial long-pulse claim ({f('这也是全球首次，由一家商业公司研发建造的核聚变装置，成功实现万秒级的等离子体稳态运行', 'es_cn', quote=True)}) depends on excluding ST25(HTS)’s {fx('29 h', 'sykes')} RF pulse.</p>

    <p><strong>Figure power check.</strong> Averaging {a('0.844 GJ of incident radio-frequency energy', 'fig')} over {fx('11,339 seconds', 'es_cn')} gives {n('rf_check', 'y', 'kilo', 3)} kW. That matches the {a('flat trace near 75 kW', 'fig')}.</p>

    <h2>What is not public</h2>{pg.sec()}

    <ul class="essay-list">
      <li><strong>Temperature diagnostic details.</strong> Diagnostic method, spatial profile versus core value, and time constancy remain unstated. In {f('April 2026', 'sina')}, its CEO prioritized clear temperature data ({f('获取明确的温度数据', 'sina', quote=True)}).</li>
      <li><strong>Ion temperature</strong>, which governs fusion reactivity.</li>
      <li><strong>Density, current, and total heating.</strong> Figures plot density, current, and two RF drives only, omitting ion-cyclotron power.</li>
      <li><strong>Fuel species.</strong> Only absence of burning D-T is confirmed; hydrogen-alpha light mixes hydrogen and deuterium.</li>
      <li><strong>Magnetic field, confinement mode, confinement time, neutron yield, and shot date.</strong></li>
      <li><strong>Peer-reviewed independent measurements.</strong> Design papers stay paywalled, and public summaries conflict between {f('0.7 m', 'news010')} and {f('0.75 m', 'news025')} major radius.</li>
    </ul>

    <h2>What to watch for next</h2>{pg.sec()}

    <p>Jiemian notes HH70 targets higher temperature, longer runs, and higher current next, before HH170 chases Q &gt; 1 ({f('Q>1是下一代装置洪荒170的目标', 'jiemian', quote=True)}). Publishing ion temperature, density, and energy confinement time lets anyone evaluate triple product and fusion gain in seconds.</p>

    <p>Fusion advances step by step. Holding an all-HTS tokamak plasma steady for three hours proves hard engineering hardware progress.</p>

    <h2>The instruments</h2>

    <p>Three compiled instruments ran the physics using published equations and closed-form benchmarks. All refuse invalid input domains. Like all founding-lab packages on the public registry, these instruments remain waiting for outside checks.</p>

    <div class="essay-two-cards">
      <div class="essay-mini">
        <p class="essay-mini-kicker">fusion_reactivity {dd('replay.instruments.fusion_reactivity')} · {dd('replay.selftests_by_instrument.fusion_reactivity')} KNOWN ANSWERS</p>
        <h3>How fast fuel reacts</h3>
        <p>Computes Bosch-Hale reactivities and energies for D-T, both D-D branches, and D-³He. Verified against independent formula evaluations, a third-party fit, and nuclear tables (removing one mismatched test noted in manifest). Requires <em>ion</em> temperature inputs, blocking electron-labelled keys, across {m('fusion_reactivity', '0.2 to 100 keV')} Maxwellian plasmas.</p>
      </div>
      <div class="essay-mini">
        <p class="essay-mini-kicker">fusion_power_balance {dd('replay.instruments.fusion_power_balance')} · {dd('replay.selftests_by_instrument.fusion_power_balance')} KNOWN ANSWERS</p>
        <h3>Gain, radiation and the triple product</h3>
        <p>Models steady uniform D-T balance (fusion, alpha heating, bremsstrahlung, transport), gain Q, and ignition triple products. Verified within {m('fusion_power_balance', '3 %')} of Wurzel and Hsu benchmarks and ITER order-of-magnitude checks. Enforces matched reactivity temperature and blocks confinement times past {m('fusion_power_balance', '10 s')}, omitting line/synchrotron radiation.</p>
      </div>
      <div class="essay-mini">
        <p class="essay-mini-kicker">plasma_current_diffusion {dd('replay.instruments.plasma_current_diffusion')} · {dd('replay.selftests_by_instrument.plasma_current_diffusion')} KNOWN ANSWERS</p>
        <h3>How fast a current settles</h3>
        <p>Computes Spitzer resistivity, diffusion time, pulse counts, loop voltage, and required transformer flux. Verified against the NRL Formulary and Fitzpatrick ITER, SPARC, and JET benchmarks. Uses circular inductance and thermal trapped-electron terms without modeling current drive itself.</p>
      </div>
      <div class="essay-mini">
        <p class="essay-mini-kicker">uncertainty {dd('replay.instruments.uncertainty')} · ALREADY IN THE REGISTRY</p>
        <h3>The plain arithmetic</h3>
        <p>Evaluates volume, ratio, profile, transformer-bound, and energy formulas with replay receipts. Because its inputs declare no units, the kernel converts wired references like <code>@run:key as m^3/s</code> and marks them converted.</p>
      </div>
    </div>

    <aside class="colophon" aria-label="Verification colophon">
      <div class="colophon-top">
        <p class="eyebrow">Colophon · How this page was checked</p>
        <span class="colophon-pill">{dd('replay.steps_agreed')} / {dd('replay.steps_replayed')} steps replayed</span>
      </div>
      <p>Every <code>[rNNNN]</code> chip opens a sandboxed receipt from <strong>Invntr {dd('replay.invntr_version')}</strong> across {dd('replay.instruments_count')} Rust instruments ({dd('replay.selftests')} selftests in <code>{E(rp['sandbox'])}</code>). Sources came from direct reads by a research agent, plus {fx('Wurzel and Hsu (2022)', 'wurzel')} and {fx('Fitzpatrick (2026)', 'fitz')} read by instrument builders. A separate review agent checked every quote against sources. Fresh-lab recipe replay printed “{E(rp['verdict'])}” ({dd('replay.readings_agreed')} readings). Out of {dd('replay.references_checked')} + {dd('replay.references_converted')} links, the kernel checked {dd('replay.references_checked')} unit pairs and converted {dd('replay.references_converted')} inputs. Run titles mark figure-read and assumed inputs clearly. Clone <code>examples/checks/{SLUG}/</code> to include its imported table. Replay IDs stay local, while readings must match:</p>
      <figure class="code colophon-code" data-copy="shell">{RUST_NOTE}<pre><code><!--email_off-->{E(replay_code(rp))}<!--/email_off--></code></pre><button type="button" class="copy">Copy</button></figure>
      <p class="colophon-links">
        <a href="{E(rp['recipe_file'])}" download>Download {E(rp['recipe_file'])}</a>
        <span aria-hidden="true">·</span>
        <a href="../start.html">Install Invntr</a>
        <span aria-hidden="true">·</span>
        <a href="../agents.html">Connect over MCP</a>
        <span aria-hidden="true">·</span>
        <a href="../papers/index.html#claim-checks">All claim checks</a>
      </p>
      {vcol}
    </aside>

  </div></div>
</article>
""" + DRAWER + f'<script type="application/json" id="paper-receipts">{receipts_json}</script>\n'


DRAWER = """
<div class="rdrawer-backdrop" id="rdrawer-backdrop" hidden></div>
<aside class="rdrawer" id="rdrawer" role="dialog" aria-modal="true" aria-labelledby="rd-title" hidden>
  <div class="rdrawer-head">
    <div>
      <span class="rd-id" id="rd-id">r0000</span>
      <span class="rd-verdict" id="rd-verdict">VERIFIED</span>
    </div>
    <button type="button" class="rd-close" id="rd-close" aria-label="Close receipt">Close ×</button>
  </div>
  <div class="rdrawer-body">
    <h2 id="rd-title">Receipt</h2>
    <p class="rd-takeaway" id="rd-takeaway"></p>
    <dl class="rd-meta" id="rd-meta"></dl>
    <div class="rd-block" id="rd-files-wrap" hidden>
      <h3>Source SHA-256 Fingerprints</h3>
      <pre><code id="rd-files"></code></pre>
    </div>
    <div class="rd-block">
      <h3>Inputs</h3>
      <pre><code id="rd-inputs"></code></pre>
    </div>
    <div class="rd-block">
      <h3>Journaled Output</h3>
      <pre><code id="rd-values"></code></pre>
    </div>
  </div>
</aside>
"""


def index_card():
    """The 'Claim checks' block on the papers index."""
    d = load()
    pg = Page(d)
    rp = d["replay"]
    lo = fmt(pg.val("diffusion", "stats.n_tau_R_in_pulse.min"), "sig", 2)
    hi = fmt(pg.val("diffusion", "stats.n_tau_R_in_pulse.max"), "sig", 2)
    br = fmt(pg.val("ratio_brems", "y"), "sig", 3)
    brp = fmt(pg.val("pf_pk_brems", "y"), "sig", 2)
    return f"""
<section class="band" id="claim-checks"><div class="wrap paper-stack">
  <h2>Claim checks</h2>
  <p class="fine">A public claim tested against checked runs: what progress it shows, fusion power distance, and checked receipts.</p>
  <article class="paper-card">
    <div class="paper-card-meta">
      <span class="paper-badge">CLAIM CHECK · FUSION</span>
      <span class="paper-date">Announced 8 December 2026 · Checked {E(d['checked'])}</span>
    </div>
    <h2><a href="../checks/{SLUG}.html">Three Hours at Ten Million Degrees</a></h2>
    <p class="paper-card-sub">A Shanghai company says it held a plasma for 3 hours 9 minutes at about 0.9 keV. If as reported, this proves continuous machine control. How far fusion power remains, and checked history.</p>
    <p class="paper-card-cite">Claim: Energy Singularity, HH70 shot 10,534 (announcement of 8 December 2026)</p>
    <dl class="paper-card-stats">
      <div><dt>Current settling times in the run</dt><dd><strong>at least {lo}–{hi}</strong>, if the run is as reported</dd></div>
      <div><dt>Radiation vs fusion, if it were D-T at 0.9 keV</dt><dd><strong>{br}×</strong> at one temperature throughout; <strong>{brp}×</strong> with the more peaked of two hotter-core shapes: no break-even</dd></div>
      <div><dt>Earlier plasmas longer than 3 hours</dt><dd><strong>TRIAM-1M, QUEST, ST25(HTS)</strong></dd></div>
      <div><dt>Recipe replay</dt><dd><strong>{rp['steps_agreed']} / {rp['steps_replayed']}</strong> steps ({rp['readings_agreed']:,} readings agree)</dd></div>
    </dl>
    <div class="paper-card-actions">
      <a class="btn" href="../checks/{SLUG}.html">Read the check</a>
      <a class="paper-ghost-link" href="../checks/{E(rp['recipe_file'])}" download>Download {rp['steps_replayed']}-step recipe (.json)</a>
    </div>
  </article>
</div></section>
"""
