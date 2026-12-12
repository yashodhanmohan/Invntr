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
  <figcaption><strong>A steep curve.</strong> Each point of the line is one run of <code>fusion_reactivity</code> (Bosch-Hale fit). Between {pg.ch('10 and 20 keV')} D-T reacts {pg.n('ratio_rx_10', 'y', 'sig', 2)} to {pg.n('ratio_rx_20', 'y', 'sig', 3)} times faster than at {pg.fx('0.9 keV', 'es_cn')}. Every point assumes the ions are as hot as the temperature on the axis; HH70’s ion temperature is not published.</figcaption>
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
  <figcaption><strong>A short list of very long plasmas.</strong> Bars are drawn from the table the recipe imports; each row there quotes its source, linked in the table above. Hours are drawn at {pg.ch('3,600 s')} each. ST25(HTS)’s {pg.fx('29 h', 'sykes')} was a radio-frequency discharge in hydrogen with no published plasma current or temperature; QUEST’s {pg.fx('6 hours', 'quest')} had a current that swung between {pg.fx('2 and 6 kA', 'quest')}.</figcaption>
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
    <p class="fine">Terms in the table: lower hybrid current drive pushes the current with radio waves; an RF discharge is a plasma made and kept by radio waves; a closed flux surface is the nested magnetic shape a tokamak plasma needs; H-mode is a better-insulated way of running; YBCO and REBCO are high-temperature superconductors.</p>"""


def page(page_fn):
    global_pg = Page(load())
    return page_fn(f"checks/{SLUG}.html", "Three Hours at Ten Million Degrees — Claim check — Invntr", body(global_pg),
                   "A Shanghai company says its tokamak held a plasma for 3 hours 9 minutes at about 0.9 keV. What kind of progress that is, how far the road to fusion power still goes, and every number checked.")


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
    <p class="essay-dek">A Shanghai company says it held a plasma steady in its tokamak for more than three hours. If the run is as reported, that is a real step toward fusion machines that can run all day. Here is what kind of progress it is, how far the road to fusion power still goes, and every number checked in the open.</p>
    <div class="essay-byline">
      <div><span>Claim</span> <div>Energy Singularity’s announcement of HH70 shot {fx('10,534', 'es_cn')} ({f('Chinese', 'es_cn', link=True)} · {f('English', 'es_en')})</div></div>
      <div><span>Checked</span> <div>{dd('checked')}, from public sources only. Nobody at the company was contacted, and no paper on the run has been published.</div></div>
      <div><span>Checks</span> <div>{dd('replay.instruments_count')} compiled Rust instruments · {dd('replay.steps_agreed')}/{dd('replay.steps_replayed')} steps replayed in a fresh lab ({dd('replay.readings_agreed')} readings agree) · every computed number below opens its run</div></div>
    </div>
  </div></header>

  <div class="essay-body"><div class="wrap essay-col">

    {vtop}

    <p class="essay-drop">On {fx('8 December 2026', 'es_cn')} the Shanghai company Energy Singularity announced that its HH70 tokamak had held a plasma for {f('11,339 seconds', 'es_cn', link=True)}, {f('about 3 hours and 9 minutes', 'es_cn')}, in its experiment number {f('10,534', 'es_cn')}. It gave the plasma’s electron temperature as {f('about 0.9 keV', 'es_cn')}, which it calls {f('10 million degrees Celsius', 'es_cn')}. (A keV, a thousand electronvolts, is the unit plasma physicists use for temperature; {T09} is {n('rx_0p9', 'ion_temperature_K', 'mega', 3)} million kelvin.)</p>

    <p>A <strong>tokamak</strong> is a ring-shaped magnetic bottle. It holds a <strong>plasma</strong>, a gas so hot that its atoms have lost their electrons, away from the walls while it is heated. A fusion power plant of this kind needs a plasma that is hot enough, dense enough and keeps its heat well enough, all at once. HH70 is a small tokamak whose {f('26 magnets', 'news025')} are all made of <strong>high-temperature superconductor</strong> (HTS): wire that carries current without loss at temperatures that are easier to reach. They are designed to run at {f('20 K', 'news017')}; their temperature during this shot is not published.</p>

    <p>The news travelled fast, and some of it ran ahead of the result. Within two days, a post on X read: {f('Looks like the energy shortage is finally almost solved.', 'x_post1', quote=True)} Another said the machine {f('uses injected D-T gas as a fuel', 'x_post2', quote=True)}. Gizmodo’s page title called it a {f('Plasma Stability Record', 'gizmodo', quote=True)}, and an Eastmoney headline called it a world first ({f('全球首次', 'eastmoney', quote=True)}). Others kept it in proportion: {f('It’s an experimental step, not a solution to energy shortages.', 'x_sober', quote=True)}</p>

    <p>The excitement is fair: this is progress. This page works out what kind. The run, as reported, shows a machine that can hold a plasma steady for hours, which every fusion power plant will have to do. Fusion power itself needs a far hotter plasma, and the numbers below show how far there is to go.</p>

    <p><strong>In short:</strong></p>
    <ul>
    <li><strong>If the run is as reported, it was truly steady.</strong> The plasma’s current had time to settle at least {n('diffusion', 'stats.n_tau_R_in_pulse.min', 'sig', 2)} times over, so nothing from the start-up was carrying it.</li>
    <li><strong>The next mountain is temperature.</strong> If the fuel were D-T with ions at {T09}, it would react {n('ratio_rx_10', 'y', 'sig', 2)} to {n('ratio_rx_20', 'y', 'sig', 3)} times more slowly than at the temperatures a power plant needs. Closing that gap is the job of the machines that come next.</li>
    <li><strong>It joins a short list of very long plasmas.</strong> A university tokamak in Japan, TRIAM-1M, ran {f('11,406 s (3 h 10 min)', 'triam02')}, reported in {fx('2002', 'triam02')}. What is new here is the magnets: we found no longer current-carrying plasma in a tokamak built entirely on high-temperature superconductors.</li>
    <li><strong>The company described it with care.</strong> Jiemian reports it as saying that neither the duration nor the temperature is energy gain ({f('都不是能量增益', 'jiemian', quote=True)}).</li>
    </ul>

    <h2>What three hours shows, if the numbers are as reported</h2>{pg.sec()}

    <p>A tokamak plasma carries an electric current, here {a('about 15 kA', 'eye')}. The current is part of the magnetic bottle. Most tokamaks drive it with a transformer: the central magnet, the <strong>central solenoid</strong>, changes its magnetic flux, and that pushes current around the ring. A transformer can only keep changing for so long, so the pulse ends. To run for hours, the current must be driven another way. By the company’s account, HH70 drives it with radio waves: Jiemian reports the company as saying that a long steady run also needs the plasma current held without a transformer ({f('还需以非感应方式维持等离子体电流', 'jiemian', quote=True)}).</p>

    <p>How can we tell the current was really held by the radio waves, and is not left over from the start? A current in a plasma does not stay where it was put. The plasma has electrical resistance, and over a time called the <strong>current diffusion time</strong> the current settles into whatever shape the drive now gives it. After many of those times, nothing from the start is left.</p>

    <p>We computed that time for HH70-like plasmas over the whole range of what is not published. The ranges we chose: density from {i('diffusion', '10¹⁸ to 10¹⁹')} particles per cubic metre; Z<sub>eff</sub>, a measure of impurities, from {i('diffusion', '1 to 2')}; with and without a standard correction for electrons that the magnetic field traps, which adds resistance. The sizes are the published ones: a minor radius of {f('0.25 to 0.3 m', 'news010')} and a major radius of {f('0.7', 'news010')} to {f('0.75 m', 'news025')}. Taking the reported {T09} as the electron temperature everywhere, the diffusion time comes out between {n('diffusion', 'stats.tau_R_s.min', 'sig', 2, chip=False)} and {n('diffusion', 'stats.tau_R_s.max', 'sig', 2)} seconds. The {fx('11,339-second', 'es_cn')} run is <strong>at least {n('diffusion', 'stats.n_tau_R_in_pulse.min', 'sig', 2, chip=False)} to {n('diffusion', 'stats.n_tau_R_in_pulse.max', 'sig', 2)}</strong> of those times long. That is a lower bound: we used the longest common definition of the diffusion time, and shorter ones give a higher count (the paper our instrument is checked against finds the shortest safe ramp {f('about one fifth of the conventional resistive diffusion timescale', 'fitz', quote=True)}). If the run is as reported, the current had settled thousands of times over. The temperature matters: if the plasma was cooler on average than {T09}, the count is higher; if {T09} is an average and the core was hotter, the core’s count is lower.</p>

    <p>Could a transformer alone have held that current? It would have needed a <strong>loop voltage</strong>, the push around the ring, of {n('diffusion', 'stats.loop_voltage_V.min', 'sig', 1, chip=False)} to {n('diffusion', 'stats.loop_voltage_V.max', 'sig', 1)} volts for the whole three hours. A transformer’s total push is its swing of magnetic <strong>flux</strong>, counted in volt-seconds, and that comes to {n('diffusion', 'stats.flux_total_Vs.min', 'sig', 2, chip=False)} to {n('diffusion', 'stats.flux_total_Vs.max', 'sig', 2)} volt-seconds. HH70’s solenoid flux is not published, but a bound needs none: the flux through the plasma ring cannot exceed the strongest field inside it times the area it encloses. Take the highest field the company has published for its magnets, {f('3.1 tesla', 'news017')}, from a magnet test; suppose {a('no field inside the ring is stronger, and it swings fully from +3.1 to −3.1 tesla', 'assumed')}. A solenoid filling the hole inside the plasma, {a('0.5 m in radius', 'assumed')}, could then supply at most {n('cs_flux', 'y', 'sig', 2)} volt-seconds, and even the whole area inside the ring only {n('disc_flux', 'y', 'sig', 2)}. The least-demanding case above needs {n('flux_min', 'flux_total_Vs', 'sig', 2)}, {n('flux_ratio', 'y', 'sig', 2)} times more. <strong>At that field, no coil set in this machine could have supplied it.</strong> That need assumes ordinary resistance from thermal electrons at {T09} everywhere; fast electrons made by radio waves can carry current with less, which these runs do not model. The company’s figure fits: the solenoid’s current is flat after start-up, with no swing, and the loop voltage is near zero ({f('read off the company’s figure', 'es_fig')}).</p>

    <p>Why this matters: a power plant has to run for hours or days, not seconds. In the company’s words, future power plants need hours or more of continuous stable operation, and running for ten thousand seconds is an important step toward that ({f('未来的聚变电站需要连续数小时甚至更长时间的稳定运行，万秒级运行是迈向这一目标的重要一步', 'es_cn', quote=True)}). To get there, by the company’s account, it had to hold the current without a transformer, keep its superconducting magnets steady, take heat off the wall, and keep its heating systems running for three hours straight. If the run is as reported, holding a current-carrying plasma that long in a tokamak whose magnets are all HTS is real engineering progress. The company plans its next machine, HH170, as all-high-temperature-superconducting too ({f('全高温超导', 'devices', quote=True)}), so this is a test of the magnets it means to build on.</p>

    <h2>How far it is from fusion power</h2>{pg.sec()}

    <p>Three things are easy to mix up, and every number in this section depends on keeping them apart.</p>
    <ul class="essay-list">
      <li><strong>Electron temperature is not ion temperature.</strong> Fusion happens when nuclei (the ions) collide. HH70’s published {T09} is the temperature of its electrons; its ion temperature is not published.</li>
      <li><strong>The pulse length is not the confinement time.</strong> The <strong>energy confinement time</strong> is how fast the plasma would lose its heat if the heating stopped. A plasma can last three hours while losing its heat in a fraction of a second.</li>
      <li><strong>The fuel was very likely not deuterium-tritium (D-T)</strong>, the easiest fusion fuel. Jiemian reports the company as saying that this campaign involved no D-T burning plasma ({f('本轮实验不涉及氘氚燃烧等离子体', 'jiemian', quote=True)}). So every D-T number about HH70 below is a <strong>hypothetical</strong>: what would happen if this plasma were D-T, with ions as hot as its electrons. That is generous to HH70 on the ion temperature. It also assumes the plasma is {a('0.9 keV everywhere', 'assumed')}. If {T09} is an average and the core is hotter, the fusion numbers rise steeply, because fusion climbs so fast with temperature; we show by how much below.</li>
    </ul>

    <p><strong>Fusion needs a much hotter plasma.</strong> How often nuclei fuse in a hot gas is measured by the <strong>reactivity</strong>: the higher it is, the more fusion per second from the same fuel. For D-T at an ion temperature of {T09} it is {n('rx_0p9', 'sigmav_m3_s_DT', 'sci', 2)} cubic metres per second. Between {ch('10 and 20 keV')}, the band around the temperature where a power plant’s fuel needs the least confinement (see below), it is {n('ratio_rx_10', 'y', 'sig', 2)} to {n('ratio_rx_20', 'y', 'sig', 3)} times higher. That band is {n('rx_10', 'ion_temperature_K', 'mega', 3)} to {n('rx_20', 'ion_temperature_K', 'mega', 3)} million kelvin. Deuterium alone (D-D) is worse: at {T09} its reactivity is {n('rx_0p9', 'ratio_DT_to_DD_total', 'sig', 2)} times lower than D-T’s. Near {T09}, each {ch('1 %')} of temperature changes the reactivity by about {n('rx_0p9', 'dln_sigmav_dln_T_DT', 'sig', 2)} %, so an error in the temperature matters a lot; but no plausible error in a {T09} reading closes a gap of tens of thousands.</p>

    {svg_reactivity(pg)}

    <p><strong>At this temperature, a plasma loses more as light than fusion could give back.</strong> A hot plasma also loses energy as light. Electrons swerving past ions give off X-rays called <strong>bremsstrahlung</strong> (“braking radiation”). In the hypothetical D-T plasma at {a('0.9 keV everywhere', 'assumed')}, with no impurities at all, that is {a('Z_eff = 1', 'assumed')}, bremsstrahlung carries away {n('ratio_brems', 'y', 'sig', 3)} times more power than fusion makes. Impurities would only add radiation. Both grow as the square of the density, so the ratio holds at any density. Only {n('rx_0p9', 'charged_fraction_DT', 'pct', 2)} of D-T fusion power stays in the plasma to heat it, carried by alpha particles; the rest leaves with the neutrons. (The power-balance runs use the textbook {m('fusion_power_balance', '3.5 of 17.6 MeV')}, which also rounds to that.) So even with perfect insulation, the best gain that imagined plasma could reach is <strong>Q = {n('hyp_18', 'Q_ceiling_perfect_confinement', 'sig', 1)}</strong>, the same at ten times the density {c('hyp_19')}. The gain Q is fusion power over heating power: Q = 1 is break-even. For D-T with ions and electrons at one temperature and no impurities, break-even becomes possible only above {n('pb_scan', 'lowest_temperature_Q1_keV', 'sig', 2, chip=False)} keV, Q = 10 above {n('pb_scan', 'lowest_temperature_Q10_keV', 'sig', 2, chip=False)} keV, and ignition, where the fuel heats itself, above {n('pb_scan', 'ideal_ignition_temperature_keV', 'sig', 2)} keV. The published value for that last one is {f('4.3 keV', 'wurzel')}.</p>

    <p><strong>If {T09} is an average.</strong> Real plasmas are hotter at the centre, and the company has not said whether {T09} is a central value or an average. Suppose it is {a('the average over the whole volume, with the figure’s density, a line average, taken as the volume-averaged density too', 'assumed')}, and take the two profile shapes Wurzel and Hsu use ({fx('their Eq. 35', 'wurzel')}): a parabolic one, with the core at {i('pf_par_B', '1.8 keV')}, and a peaked temperature with a broad density, with the core at {i('pf_pk_B', '3.6 keV')}. Then the hypothetical D-T plasma makes {n('pf_par8_F', 'y', 'sig', 2, chip=False)} to {n('pf_pk8_F', 'y', 'sig', 2, chip=False)} times more fusion power than the flat one {c('pf_par8_F')} {c('pf_pk8_F')}. Bremsstrahlung still carries more power than fusion: {n('pf_par_brems', 'y', 'sig', 2)} times as much with the parabolic shape, {n('pf_pk_brems', 'y', 'sig', 2)} times with the peaked one. The best gain with perfect insulation is Q = {n('pf_par_Q', 'y', 'sig', 1, chip=False)} to {n('pf_pk_Q', 'y', 'sig', 1, chip=False)} {c('pf_par_Q')} {c('pf_pk_Q')}: still short of break-even. So for these two shapes the verdict holds, but the flat numbers on this page are not a ceiling: if {T09} is an average, fusion is higher than they say. If {T09} is instead the core value, the rest of the plasma is cooler and every fusion number here is lower still.</p>

    <p><strong>A hypothetical: if this exact plasma were D-T.</strong> Take the density {a('about 10¹⁸ per cubic metre', 'eye')}, ions as hot as the electrons at {a('0.9 keV, everywhere', 'assumed')}, and a plasma volume of {n('vol', 'y', 'sig', 3)} cubic metres, from {a('a round cross-section of radius 0.3 m on a 0.75 m major radius', 'assumed')}. That imagined D-T plasma would make about {n('hyp_18', 'P_fusion_MW', 'MW_mW', 2)} thousandths of a watt of fusion power. The company’s figure shows {a('about 75 kW of radio-wave power going in', 'eye')}, and that is only from two of its sources, at {f('915 and 2450 MHz', 'es_fig')}; the ion-cyclotron heating the company also used is not shown. The radio waves alone carry {n('ratio_rf_18', 'y', 'mega', 2)} million times more power than this imagined D-T plasma would make in fusion; with the hotter-core profiles above, still {n('pf_par_rf', 'y', 'sig', 2)} and {n('pf_pk_rf', 'y', 'sig', 2)} times more. If the density on the figure is really 10¹⁹, not 10¹⁸, the flat plasma’s fusion power is {n('hyp_19', 'P_fusion_MW', 'MW_W', 2)} watts and the radio waves still carry {n('ratio_rf_19', 'y', 'sig', 2)} times more.</p>

    <p><strong>What a power plant needs.</strong> The condition for fusion power is summed up by the <strong>triple product</strong>: density × temperature × energy confinement time, counted here in keV seconds per cubic metre. For D-T at {i('need_15', '15 keV')}, break-even needs {n('need_15', 'triple_required_Q1_keV_s_m3', 'sci', 2, chip=False)}, Q = 10 needs {n('need_15', 'triple_required_Q10_keV_s_m3', 'sci', 2, chip=False)}, and ignition {n('need_15', 'triple_required_ignition_keV_s_m3', 'sci', 2)}. Over all temperatures, ignition needs least at about {n('pb_scan', 'triple_min_ignition_temperature_keV', 'sig', 2, chip=False)} keV: {n('pb_scan', 'triple_min_ignition_keV_s_m3', 'sci', 2)}, close to the published {f('2.9 × 10²¹ at 14 keV', 'wurzel_t3')} ({fx('Wurzel and Hsu, Table III', 'wurzel')}). For scale, ITER, the large international tokamak being built in France, is designed for Q = 10 with an ion temperature of {f('8.0 keV', 'iter')}, a density of {f('10.1 × 10¹⁹', 'iter')} per cubic metre and a confinement time of {f('3.7 s', 'iter')} ({fx('ITER Technical Basis, Table 4.3.1-1', 'iter')}): a triple product of {n('iter', 'triple_product_keV_s_m3', 'sci', 2)}. That is about the ignition number above, but it is no contradiction: ITER runs at {fx('8 keV', 'iter')}, below the best temperature, and at {i('iter', '8 keV')} this simple model needs {n('iter', 'triple_required_Q10_keV_s_m3', 'sci', 2, chip=False)} for Q = 10 and {n('iter', 'triple_required_ignition_keV_s_m3', 'sci', 2, chip=False)} for ignition {c('iter')}.</p>

    <p><strong>A generous bound.</strong> HH70’s own triple product cannot be computed from what is public: its energy confinement time is not published. So imagine a far better plasma. Grant it {a('an energy confinement time of 0.8 s', 'assumed')}, the largest that a published compilation lists for any machine that has run: {f('JET’s, in 1991', 'wurzel')}, a far larger machine ({f('Wurzel and Hsu 2022, Table VI', 'wurzel', link=True)}, column τ<sub>E</sub>*, their own slightly stricter definition; the measured value behind it is somewhat larger). ITER is designed for {fx('3.7 s', 'iter')}. At the stated {T09} no confinement time at all reaches break-even, as above {c('hyp_18')}. So grant it {a('15 keV ions everywhere and D-T fuel', 'assumed')} as well, at the density on the figure. That imagined plasma would have {n('gen_18', 'ratio_ignition', 'pct', 2, chip=False)} of the triple product ignition needs at that temperature, and {n('gen_18', 'ratio_Q1', 'pct', 2)} of what break-even needs. At ten times the density: {n('gen_19', 'ratio_ignition', 'pct', 2, chip=False)} and {n('gen_19', 'ratio_Q1', 'pct', 2)}. These are bounds on an imagined plasma, not measurements of HH70.</p>

    <p>None of this takes anything away from the run. HH70 was not built to make fusion power, and the company says so plainly (below). A power plant needs two things at once: a plasma hot enough to fuse, and a machine that can hold it for hours. This run is about the second. The distance from {T09} to a power plant is the distance its next machines are meant to cover.</p>

    <h2>Where it stands among long plasmas</h2>{pg.sec()}

    <p>Several posts and headlines compared the run with WEST’s {f('1,337 seconds', 'west')} in {fx('2025', 'west')} and called it a record. Gizmodo, for one, wrote: {f('The previous record, 1,337 seconds, or 22.28 minutes, was set by the French tokamak WEST in February 2025.', 'gizmodo', quote=True)} The fuller history is worth knowing. It shows how long people have worked at this, and what is new in this run.</p>

    {record_table(pg)}

    {svg_long_plasmas(pg)}

    <p><strong>What is new here.</strong> We found no earlier plasma that beats it as <em>the longest current-carrying plasma in a tokamak whose magnets are all high-temperature superconductor</em>, with a current of {a('about 15 kA', 'eye')}, or as the longest current-carrying tokamak plasma in a machine built by a private company. We cannot prove a negative, so read that as “no counter-example found”.</p>

    <p><strong>Who went long before.</strong> Others have run longer, so this is not the longest tokamak plasma, nor the first tokamak past {fx('10,000 seconds', 'es_cn')}: TRIAM-1M, a {fx('superconducting tokamak', 'triam02')}, ran {f('11,406 s (3 h 10 min)', 'triam02')}, reported at the IAEA Fusion Energy Conference of {fx('2002', 'triam02')}, and {f('more than 5h16min', 'triam04', quote=True)} by {f('October 2004', 'triam_arxiv')}. So it is not a superconducting-tokamak record either. QUEST and ST25(HTS) ran longer still, so it is not a record for magnetic confinement in general. WEST’s and EAST’s runs are a different kind of achievement, not a baseline for this one: they used megawatts of heating ({f('2 MW', 'west')} at WEST) and gigajoules of energy ({f('3.05 GJ', 'east')} at EAST), against {a('0.844 GJ', 'fig')} from HH70’s two radio-frequency sources.</p>

    <p><strong>One open question, about ST25(HTS).</strong> Whether the company’s claim to be the first commercial machine past {fx('10,000 seconds', 'es_cn')} holds depends on one unpublished fact. Tokamak Energy, also a private company, ran a {f('29 h RF discharge', 'sykes', quote=True)} in {f('June 2015', 'sykes')} in ST25(HTS), whose coils were all HTS; its own site says {f('First HTS tokamak sustained pulse for >24 hours', 'te_about', quote=True)}. That was a discharge in hydrogen at {f('about 0.1 tesla', 'sykes')}, with no published plasma current or temperature, so it may not have been a current-carrying tokamak plasma. If it was not, the claim holds for current-carrying plasmas; if it was, it does not. The same caution covers the company’s standing description of HH70 as the world’s first all-high-temperature-superconducting tokamak ({f('全球首台全高温超导托卡马克', 'es_cn', quote=True)}): Tokamak Energy describes ST25-HTS, years earlier, as {f('the world’s first tokamak to use exclusively high temperature superconducting magnets', 'te_about', quote=True)}.</p>

    <h2>What the company itself said</h2>{pg.sec()}

    <p>The company described its result with care; the overstatement came from posts and headlines, not from its physics. Its announcement did not say that there was no energy gain; the company said so the next day, to Jiemian. Jiemian reports that on {f('9 December', 'jiemian')} the company told it that the {f('10,000 seconds', 'jiemian')} answers whether the machine can run stably for a long time, that the {f('10 million degrees', 'jiemian')} is the electron temperature, and that neither is energy gain ({f('都不是能量增益', 'jiemian', quote=True)}). Jiemian also reports that this campaign had no D-T burning plasma and that Q &gt; 1 is the goal of the company’s next machine, HH170 ({f('Q>1是下一代装置洪荒170的目标', 'jiemian', quote=True)}), and that {fx('10 million degrees', 'jiemian')} for ten thousand seconds was the campaign’s first goal ({f('1000万摄氏度、万秒级运行是第一个实验目标', 'jiemian', quote=True)}), with higher temperature, longer runs and more plasma current to come.</p>

    <p>Two of its sentences about being first need a note: one does not hold as worded, and one needs a qualifier. Its announcement says the run {f('brings the steady-state operating time of superconducting tokamaks into the hour range', 'es_en', quote=True)}: TRIAM-1M was a superconducting tokamak, and it was already there in a paper at the IAEA conference of {fx('2002', 'triam02')}. And its claim that this is the first time a fusion device built by a commercial company has run steadily for ten thousand seconds ({f('这也是全球首次，由一家商业公司研发建造的核聚变装置，成功实现万秒级的等离子体稳态运行', 'es_cn', quote=True)}) holds only if ST25(HTS)’s {fx('29 h', 'sykes')} discharge does not count, as above.</p>

    <p><strong>The company’s own figure adds up.</strong> Its {a('0.844 GJ of incident radio-frequency energy', 'fig')} over the {fx('11,339 seconds', 'es_cn')} is an average of {n('rf_check', 'y', 'kilo', 3)} kilowatts, which matches the {a('flat trace near 75 kW', 'fig')} on the same figure.</p>

    <h2>What is not public</h2>{pg.sec()}

    <ul class="essay-list">
      <li><strong>How the {T09} was measured.</strong> Which instrument, whether it is the core value or an average, and whether it held for the whole three hours. In {f('April 2026', 'sina')} the company’s chief executive named obtaining clear temperature data as a goal for the second half of the year ({f('获取明确的温度数据', 'sina', quote=True)}).</li>
      <li><strong>The ion temperature</strong>, which is what fusion depends on.</li>
      <li><strong>The density, the plasma current and the heating power</strong> appear only on the company’s figure, not in its text. The total heating power is not shown: the figure gives only the two radio-frequency sources, not the ion-cyclotron heating.</li>
      <li><strong>The fuel.</strong> Only that there was no D-T burning plasma. The figure includes a hydrogen-alpha light channel, which does not tell hydrogen from deuterium.</li>
      <li><strong>The magnetic field during the shot</strong>, the confinement mode, the energy confinement time, any neutron or fusion yield, and the date of the shot.</li>
      <li><strong>Independent checks.</strong> We found no peer-reviewed paper on the run and no independent measurement. The machine’s design paper and magnet paper exist, but we could not open them, and the company’s own summaries differ on the major radius ({f('0.7 m', 'news010')} and {f('0.75 m', 'news025')}).</li>
    </ul>

    <h2>What to watch for next</h2>{pg.sec()}

    <p>The company has said where it is going. Jiemian reports it as saying that higher temperature, longer runs and more plasma current come next on this machine, and that Q &gt; 1 is the goal of its next one, HH170 ({f('Q>1是下一代装置洪荒170的目标', 'jiemian', quote=True)}). Three numbers would show how far along it is, and none of them needs a power plant to measure: the ion temperature, the density and the energy confinement time. When they are published, the instruments below turn them into a triple product and a gain in seconds, and anyone can check the result.</p>

    <p>Fusion will be built out of steps like this one. Each looks small beside the goal, and each is hard to do at all. If the run is as reported, a machine that holds its plasma steady for hours on a new kind of magnet is one of those steps, and it is good news.</p>

    <h2>The instruments</h2>

    <p>Three new instruments did the physics. Each must pass known answers before it may run: numbers printed in published sources, and closed forms worked outside the program. Each refuses inputs outside its stated range. The founding lab listed them in the Invntr registry; like every instrument there today, they are waiting for outside checks.</p>

    <div class="essay-two-cards">
      <div class="essay-mini">
        <p class="essay-mini-kicker">fusion_reactivity {dd('replay.instruments.fusion_reactivity')} · {dd('replay.selftests_by_instrument.fusion_reactivity')} KNOWN ANSWERS</p>
        <h3>How fast fuel reacts</h3>
        <p>The reactivity of D-T, both D-D branches and D-³He from the Bosch-Hale fit, and the energy each reaction releases. <strong>Checked</strong> against the formula evaluated independently, a third-party evaluation of the fit, and two independent nuclear-data tables; one pre-registered comparison with one of those tables failed and was removed, not widened, as its notes say. <strong>Limits:</strong> its input is the <em>ion</em> temperature, and it refuses an input named as an electron temperature; it cannot tell what a number passed under the ion name really is. Maxwellian ions only; D-T valid from {m('fusion_reactivity', '0.2 to 100 keV')}.</p>
      </div>
      <div class="essay-mini">
        <p class="essay-mini-kicker">fusion_power_balance {dd('replay.instruments.fusion_power_balance')} · {dd('replay.selftests_by_instrument.fusion_power_balance')} KNOWN ANSWERS</p>
        <h3>Gain, radiation and the triple product</h3>
        <p>A steady, uniform D-T plasma: fusion, alpha heating, bremsstrahlung and transport, the gain Q, the best Q with perfect confinement, and the triple product needed for break-even, Q = 10 and ignition. <strong>Checked</strong> against the published minima and ignition temperature of Wurzel and Hsu, to within {m('fusion_power_balance', '3 %')}, closed forms, and ITER’s design point only as an order-of-magnitude check (its Q within a factor of about three, its powers within two). <strong>Limits:</strong> one temperature for ions and electrons, flat profiles, D-T only, no line or synchrotron radiation. It cannot itself tell at what temperature a reactivity was evaluated: declared, a mismatch is refused (every run here declares it); undeclared, it only warns when the value is far from the Bosch-Hale one. It refuses a confinement time above {m('fusion_power_balance', '10 s')}, which is almost always a pulse length passed by mistake.</p>
      </div>
      <div class="essay-mini">
        <p class="essay-mini-kicker">plasma_current_diffusion {dd('replay.instruments.plasma_current_diffusion')} · {dd('replay.selftests_by_instrument.plasma_current_diffusion')} KNOWN ANSWERS</p>
        <h3>How fast a current settles</h3>
        <p>Spitzer resistivity, the current diffusion time, how many fit in a pulse, and the loop voltage and flux a transformer would need. <strong>Checked</strong> against the NRL Plasma Formulary and Fitzpatrick’s published diffusion times for ITER, SPARC and JET, and it brackets ITER’s published loop voltage between its two resistivity limits. <strong>Limits:</strong> thermal electrons, uniform temperature and current, a circular cross-section for the inductance, a simple trapped-electron correction; it does not model the current drive itself.</p>
      </div>
      <div class="essay-mini">
        <p class="essay-mini-kicker">uncertainty {dd('replay.instruments.uncertainty')} · ALREADY IN THE REGISTRY</p>
        <h3>The plain arithmetic</h3>
        <p>Ratios between runs, the assumed plasma volume, the profile averages, the transformer bound and the energy check are formulas evaluated by this instrument, so they carry receipts too. Its inputs declare no unit, so each value passed into it is converted by the kernel from the unit its source run declares (written <code>@run:key as m^3/s</code>); the kernel records these as converted, not checked.</p>
      </div>
    </div>

    <aside class="colophon" aria-label="Verification colophon">
      <div class="colophon-top">
        <p class="eyebrow">Colophon · How this page was checked</p>
        <span class="colophon-pill">{dd('replay.steps_agreed')} / {dd('replay.steps_replayed')} steps replayed</span>
      </div>
      <p>Every bracketed <code>[rNNNN]</code> citation opens a sandboxed run made with <strong>Invntr {dd('replay.invntr_version')}</strong> and {dd('replay.instruments_count')} compiled Rust instruments ({dd('replay.selftests')} known answers, passed in <code>{E(rp['sandbox'])}</code> before any run). The sources were gathered by a research agent, which marked what it read itself and what came through a summary; only what it read itself is used here, except two papers, {fx('Wurzel and Hsu (2022)', 'wurzel')} and {fx('Fitzpatrick (2026)', 'fitz')}, which the agents that built the instruments and revised this page read directly. A separate review agent then checked the draft’s quotes and numbers against their sources. The runs were saved as one recipe and replayed once in a fresh lab, which printed: “{E(rp['verdict'])}” ({dd('replay.readings_agreed')} readings). Of the {dd('replay.references_checked')} + {dd('replay.references_converted')} values passed between runs, the kernel checked {dd('replay.references_checked')} against the units declared on both sides; the other {dd('replay.references_converted')}, into the arithmetic instrument, it converted from the unit their source declares, because that instrument’s inputs declare none. Inputs read off the company’s figure or assumed are marked where they are used, in each run’s title and in the recipe’s note. The recipe imports a small sourced table, so fetch its folder (<code>examples/checks/{SLUG}/</code>), not just the file. Your lab numbers its runs itself, so a replay's run ids will not match the ones cited here; the readings are what must agree. To replay it, install the pinned instruments from the registry and run the recipe:</p>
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
  <p class="fine">A public claim, held up against checked runs: what kind of progress it is, how far there is still to go, and every number with its receipt.</p>
  <article class="paper-card">
    <div class="paper-card-meta">
      <span class="paper-badge">CLAIM CHECK · FUSION</span>
      <span class="paper-date">Announced 8 December 2026 · Checked {E(d['checked'])}</span>
    </div>
    <h2><a href="../checks/{SLUG}.html">Three Hours at Ten Million Degrees</a></h2>
    <p class="paper-card-sub">A Shanghai company says its tokamak held a plasma for 3 hours 9 minutes at an electron temperature of about 0.9 keV. If as reported, a real step toward machines that can run all day. How far that is from fusion power, and where it stands among long plasmas.</p>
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
