//! Sweeps in the window. The kernel journals a sweep as one record (`kind: "sweep"`, `of` the
//! instrument swept, `members` its runs, `values.table` one row per member keyed by run id) and
//! each member as an ordinary run carrying `"sweep": "<id>"`. Here: the journal grouped so a
//! sweep is one row with its members folded under it, the sweep's question and numbers in words
//! and units, and the spread drawn in the middle (a histogram, or a sorted strip when there are
//! few members, plus each reading against each varied input). Nothing is computed that the
//! kernel did not record: the statistics and the criterion are the sweep's own readings.

use crate::present::{self, fmt_num};
use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub fn is_sweep(r: &Value) -> bool {
    r["kind"] == "sweep"
}

// ---------------------------------------------------------------------------------------------
// Grouping

/// The journal as the left panel lists it: each study's rows (run ids, sweeps standing for their
/// members) and the loose rows, newest first. A member is folded under its sweep only when the
/// sweep record is in the journal; otherwise it is an ordinary row.
pub struct Groups {
    /// (study name, note, row ids in run order).
    pub studies: Vec<(String, String, Vec<String>)>,
    pub loose: Vec<String>,
}

/// The row a run is listed under: its sweep when that sweep is journalled, else itself.
pub fn row_of<'a>(r: &'a Value, sweeps: &HashSet<&str>) -> Option<&'a str> {
    match r["sweep"].as_str() {
        Some(s) if sweeps.contains(s) => Some(s),
        _ => r["id"].as_str(),
    }
}

pub fn group(journal: &[Value], studies: &[Value], shown: &dyn Fn(&Value) -> bool) -> Groups {
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let sweeps: HashSet<&str> = journal.iter().filter(|r| is_sweep(r)).filter_map(|r| r["id"].as_str()).collect();
    let mut in_study: HashSet<String> = HashSet::new();
    let mut out = vec![];
    for st in studies {
        let mut rows: Vec<String> = vec![];
        for id in st["runs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let Some(r) = by_id.get(id) else { continue };
            let Some(row) = row_of(r, &sweeps) else { continue };
            in_study.insert(row.to_string());
            if rows.iter().any(|x| x == row) {
                continue;
            }
            if by_id.get(row).is_some_and(|x| shown(x)) {
                rows.push(row.to_string());
            }
        }
        rows.sort();
        out.push((st["name"].as_str().unwrap_or("").to_string(), st["note"].as_str().unwrap_or("").to_string(), rows));
    }
    // Claims and reviews name their study in the record (`studies.json` does not list them).
    for r in journal.iter().filter(|r| matches!(r["kind"].as_str(), Some("claim") | Some("review"))) {
        let (Some(id), Some(name)) = (r["id"].as_str(), r["study"].as_str()) else { continue };
        let Some(g) = out.iter_mut().find(|(n, _, _)| n == name) else { continue };
        in_study.insert(id.to_string());
        if shown(r) && !g.2.iter().any(|x| x == id) {
            g.2.push(id.to_string());
            g.2.sort();
        }
    }
    let loose = journal
        .iter()
        .rev()
        .filter(|r| shown(r))
        .filter(|r| row_of(r, &sweeps) == r["id"].as_str())
        .filter_map(|r| r["id"].as_str())
        .filter(|id| !in_study.contains(*id))
        .map(String::from)
        .collect();
    Groups { studies: out, loose }
}

// ---------------------------------------------------------------------------------------------
// Members

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// The run id (empty when the member never got one).
    pub id: String,
    /// Its draw number, 1-based, in the sweep's own order.
    pub n: usize,
    pub ok: bool,
    /// Each collected reading (one or more numbers: a `*` path may match several cases).
    pub readings: Vec<Vec<f64>>,
    /// Each varied input's value.
    pub inputs: Vec<Option<f64>>,
    pub meets: Option<bool>,
    pub error: Option<String>,
}

fn nums(v: &Value) -> Vec<f64> {
    match v {
        Value::Number(n) => n.as_f64().into_iter().collect(),
        Value::Array(a) => a.iter().filter_map(Value::as_f64).collect(),
        _ => vec![],
    }
}

/// Collected reading paths and varied input paths, as the sweep recorded them.
pub fn collected(r: &Value) -> Vec<String> {
    r["values"]["collected"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}
pub fn varied(r: &Value) -> Vec<String> {
    r["values"]["varied"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

/// The members from the sweep's table, in draw order.
pub fn members(r: &Value) -> Vec<Member> {
    let col = collected(r);
    let var = varied(r);
    let mut out: Vec<Member> = r["values"]["table"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, row)| Member {
            id: if key.starts_with("member_") { String::new() } else { key.clone() },
            n: row["n"].as_u64().unwrap_or(0) as usize,
            ok: row["status"] == "ok",
            readings: col.iter().map(|c| nums(&row[c.as_str()])).collect(),
            inputs: var.iter().map(|p| row[p.as_str()].as_f64()).collect(),
            meets: row["meets"].as_bool(),
            error: row["error"].as_str().map(String::from),
        })
        .collect();
    out.sort_by_key(|m| m.n);
    out
}

// ---------------------------------------------------------------------------------------------
// Words and units

/// "grid 3 × 3", "200 random draws", "grid 3 × 2, 10 random draws each" (as `bench report`).
pub fn shape(spec: &Value) -> String {
    let dims: Vec<String> = spec["grid"].as_object().into_iter().flatten().map(|(_, g)| g.as_array().map(Vec::len).or(g["n"].as_u64().map(|n| n as usize)).unwrap_or(0).to_string()).collect();
    let random = spec["random"].as_object().is_some_and(|m| !m.is_empty());
    let count = spec["count"].as_u64().unwrap_or(1);
    match (dims.is_empty(), random) {
        (false, true) => format!("grid {}, {count} random draws each", dims.join(" × ")),
        (false, false) => format!("grid {}", dims.join(" × ")),
        _ => format!("{count} random draws"),
    }
}

/// An instrument's title without its parenthetical ("Clamped strip (exact)" is "Clamped strip").
fn plain_title(t: &str) -> String {
    match t.rfind(" (") {
        Some(i) if t.ends_with(')') => t[..i].to_string(),
        _ => t.to_string(),
    }
}

/// "Tolerance study of Clamped strip: 200 random draws", "Grid sweep of Clamped strip: grid 3 × 3".
pub fn title(r: &Value, manifest: Option<&Value>) -> String {
    let of = r["of"].as_str().unwrap_or("?");
    let name = manifest.and_then(|m| m["present"]["title"].as_str()).map(plain_title).unwrap_or_else(|| of.to_string());
    let random = r["inputs"]["random"].as_object().is_some_and(|m| !m.is_empty());
    let kind = if random { "Tolerance study" } else { "Grid sweep" };
    format!("{kind} of {name}: {}", shape(&r["inputs"]))
}

const SUFFIXES: [(&str, &str); 13] = [
    ("_N_per_m", "N/m"),
    ("_MPa", "MPa"),
    ("_GPa", "GPa"),
    ("_Pa", "Pa"),
    ("_Hz", "Hz"),
    ("_deg", "°"),
    ("_mm", "mm"),
    ("_kg", "kg"),
    ("_m", "m"),
    ("_g", "g"),
    ("_s", "s"),
    ("_N", "N"),
    ("_J", "J"),
];

/// The last named segment of a path (`cases.*.natural_frequency_Hz` is `natural_frequency_Hz`).
fn leaf(path: &str) -> &str {
    path.split('.').rev().find(|s| *s != "*" && s.parse::<usize>().is_err()).unwrap_or(path)
}

/// A reading's or input's label and unit: from the swept instrument's `present` block (levers,
/// key figures, table columns), its input schema, else from the key's name and unit suffix.
pub fn label_unit(path: &str, manifest: Option<&Value>) -> (String, String) {
    let first = path.split('.').next().unwrap_or(path);
    let lf = leaf(path);
    let index = path.split('.').find_map(|s| s.parse::<usize>().ok());
    let p = manifest.map(|m| &m["present"]);
    let mut specs: Vec<&Value> = vec![];
    if let Some(p) = p {
        specs.extend(p["levers"].as_array().into_iter().flatten());
        specs.extend(p["key"].as_array().into_iter().flatten());
        for t in p["tables"].as_array().into_iter().flatten() {
            specs.extend(t["columns"].as_array().into_iter().flatten());
        }
    }
    let schema_unit = manifest.and_then(|m| m["inputs"]["properties"][first]["unit"].as_str()).map(String::from);
    let found = specs.iter().find(|s| s["key"].as_str() == Some(path)).or_else(|| specs.iter().find(|s| s["key"].as_str() == Some(lf)).or_else(|| specs.iter().find(|s| s["key"].as_str() == Some(first))));
    let suffix = SUFFIXES.iter().find(|(s, _)| lf.ends_with(s)).map(|(s, u)| (*s, u.to_string()));
    let mut label = match found.and_then(|s| s["label"].as_str()) {
        Some(l) => l.to_string(),
        None => {
            let base = suffix.as_ref().map(|(s, _)| &lf[..lf.len() - s.len()]).unwrap_or(lf).replace('_', " ");
            let mut c = base.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    };
    if let Some(i) = index {
        label = format!("{label}, case {}", i + 1);
    }
    let unit = found.and_then(|s| s["unit"].as_str()).map(String::from).or(schema_unit).or(suffix.map(|(_, u)| u)).unwrap_or_default();
    (invntr_registry_core::typeset::plain_basic(&label), unit)
}

/// A display scale for a unit, chosen from a typical size: (multiply by, unit shown).
/// Thicknesses of 80 µm read as micrometres, stiffnesses of 185 GPa as gigapascals.
pub fn scale(unit: &str, typical: f64) -> (f64, String) {
    let t = typical.abs();
    match unit {
        "m" if t > 0.0 && t < 1e-3 => (1e6, "µm".into()),
        "m" if t > 0.0 && t < 1.0 => (1e3, "mm".into()),
        "Pa" if t >= 1e9 => (1e-9, "GPa".into()),
        "Pa" if t >= 1e6 => (1e-6, "MPa".into()),
        "Pa" if t >= 1e3 => (1e-3, "kPa".into()),
        "kg" if t > 0.0 && t < 1.0 => (1e3, "g".into()),
        u => (1.0, u.to_string()),
    }
}

/// A number with its unit, scaled and to `digits` significant figures ("80.0 µm" is "80 µm").
pub fn qty(x: f64, unit: &str, typical: f64, digits: usize) -> String {
    let (k, u) = scale(unit, typical);
    let u = invntr_registry_core::typeset::unit(&u);
    let s = fmt_num(x * k, digits);
    if u.is_empty() {
        s
    } else if u == "°" {
        format!("{s}°")
    } else {
        format!("{s} {u}")
    }
}

/// How one input was varied, in words: "normal, mean 80 µm, spread (sd) 1 µm".
pub fn varied_words(spec: &Value, path: &str, unit: &str) -> String {
    let g = &spec["grid"][path];
    let r = &spec["random"][path];
    let pair = |k: &str| r[k].as_array().and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
    if let Some((m, sd)) = pair("normal") {
        return format!("normal, mean {}, spread (sd) {}", qty(m, unit, m, 4), qty(sd, unit, m, 3));
    }
    if let Some((lo, hi)) = pair("uniform") {
        return format!("uniform from {} to {}", qty(lo, unit, hi, 4), qty(hi, unit, hi, 4));
    }
    if let Some(a) = g.as_array() {
        let xs: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
        let t = xs.iter().fold(0f64, |m, x| m.max(x.abs()));
        return format!("{} steps: {}", xs.len(), xs.iter().map(|x| qty(*x, unit, t, 4)).collect::<Vec<_>>().join(", "));
    }
    if let (Some(a), Some(b), Some(n)) = (g["from"].as_f64(), g["to"].as_f64(), g["n"].as_u64()) {
        return format!("{n} even steps from {} to {}", qty(a, unit, b, 4), qty(b, unit, b, 4));
    }
    "varied".into()
}

/// "42 %" from 0.42; "0.5 %" when small.
pub fn pct(f: f64) -> String {
    let p = 100.0 * f;
    if p != 0.0 && p.abs() < 1.0 { format!("{} %", fmt_num(p, 1)) } else { format!("{} %", p.round()) }
}

/// The criterion in words: "Frequency between 24.18 and 25.16 Hz".
pub fn criterion_words(r: &Value, manifest: Option<&Value>) -> Vec<String> {
    let w = if r["values"]["criterion"]["within"].is_array() { &r["values"]["criterion"]["within"] } else { &r["inputs"]["within"] };
    w.as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let path = c["path"].as_str().unwrap_or("");
            let (l, u) = label_unit(path, manifest);
            let (lo, hi) = (c["min"].as_f64(), c["max"].as_f64());
            let t = hi.or(lo).unwrap_or(1.0);
            match (lo, hi) {
                (Some(a), Some(b)) => format!("{l} between {} and {}", fmt_num(scale(&u, t).0 * a, 5), qty(b, &u, t, 5)),
                (Some(a), None) => format!("{l} at least {}", qty(a, &u, t, 5)),
                (None, Some(b)) => format!("{l} at most {}", qty(b, &u, t, 5)),
                _ => l,
            }
        })
        .collect()
}

/// The journal line under a sweep row: the share meeting the criterion and the first reading's
/// 5–95 % range.
pub fn line(r: &Value, manifest: Option<&Value>) -> String {
    let v = &r["values"];
    let mut parts = vec![];
    if let Some(f) = v["criterion"]["fraction"].as_f64() {
        parts.push(format!("{} meet the criterion", pct(f)));
    }
    if let Some(path) = collected(r).first() {
        let st = &v["stats"][path.as_str()];
        if let (Some(a), Some(b)) = (st["p5"].as_f64(), st["p95"].as_f64()) {
            let (l, u) = label_unit(path, manifest);
            parts.push(format!("{l} {} to {} (5–95 %)", fmt_num(scale(&u, b).0 * a, 4), qty(b, &u, b, 4)));
        }
    }
    if v["failed"].as_u64().unwrap_or(0) > 0 {
        parts.push(format!("{} did not finish", v["failed"]));
    }
    parts.join(" · ")
}

// ---------------------------------------------------------------------------------------------
// Drawing

/// Round numbers for an axis between `lo` and `hi`, about `n` of them.
pub fn ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    if !(hi > lo) || !lo.is_finite() || !hi.is_finite() {
        return vec![lo];
    }
    let raw = (hi - lo) / n.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|k| k * mag).find(|s| *s >= raw).unwrap_or(10.0 * mag);
    let mut out = vec![];
    let mut t = (lo / step).ceil() * step;
    while t <= hi + step * 1e-9 {
        out.push(if t.abs() < step * 1e-9 { 0.0 } else { t });
        t += step;
    }
    out
}

/// Bins for a histogram: (lower edge, upper edge, count).
pub fn histogram(xs: &[f64], bins: usize) -> Vec<(f64, f64, usize)> {
    let (lo, hi) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    if xs.is_empty() || !lo.is_finite() {
        return vec![];
    }
    let bins = bins.max(1);
    let w = if hi > lo { (hi - lo) / bins as f64 } else { 1.0 };
    let mut out: Vec<(f64, f64, usize)> = (0..bins).map(|i| (lo + w * i as f64, lo + w * (i + 1) as f64, 0)).collect();
    for x in xs {
        let i = (((x - lo) / w) as usize).min(bins - 1);
        out[i].2 += 1;
    }
    out
}

/// Bins split by verdict: (lower edge, upper edge, meeting, missing, not judged).
pub fn histogram_split(xs: &[(f64, Option<bool>)], bins: usize) -> Vec<(f64, f64, usize, usize, usize)> {
    let plain: Vec<f64> = xs.iter().map(|x| x.0).collect();
    let mut out: Vec<(f64, f64, usize, usize, usize)> = histogram(&plain, bins).into_iter().map(|(a, b, _)| (a, b, 0, 0, 0)).collect();
    if out.is_empty() {
        return out;
    }
    let (lo, w) = (out[0].0, out[0].1 - out[0].0);
    let n = out.len();
    for (x, m) in xs {
        let i = (((x - lo) / w) as usize).min(n - 1);
        match m {
            Some(true) => out[i].2 += 1,
            Some(false) => out[i].3 += 1,
            None => out[i].4 += 1,
        }
    }
    out
}

const GOOD: Color32 = Color32::from_rgb(46, 150, 90);
const MISS: Color32 = Color32::from_rgb(200, 80, 60);
const NEUTRAL: Color32 = Color32::from_rgb(90, 110, 140);
const BAND: Color32 = Color32::from_rgba_premultiplied(9, 32, 18, 36);

fn member_color(m: &Member) -> Color32 {
    match m.meets {
        Some(true) => GOOD,
        Some(false) => MISS,
        None => NEUTRAL,
    }
}

pub struct Plot<'a> {
    pub r: &'a Value,
    pub manifest: Option<&'a Value>,
    pub members: &'a [Member],
    /// Which collected reading is drawn.
    pub reading: usize,
    pub selected: Option<&'a str>,
    pub ink: Color32,
    pub muted: Color32,
    pub grid: Color32,
    pub panel: Color32,
}

/// The criterion band on reading `path`, if any.
fn band(r: &Value, path: &str) -> Option<(Option<f64>, Option<f64>)> {
    let w = if r["values"]["criterion"]["within"].is_array() { &r["values"]["criterion"]["within"] } else { &r["inputs"]["within"] };
    w.as_array()?.iter().find(|c| c["path"] == path).map(|c| (c["min"].as_f64(), c["max"].as_f64()))
}

impl Plot<'_> {
    /// The spread in `rect`: a histogram (or a sorted strip when few), then each reading against
    /// each varied input. Returns the member clicked.
    pub fn show(&self, ui: &mut egui::Ui, rect: Rect) -> Option<String> {
        let col = collected(self.r);
        let var = varied(self.r);
        let Some(path) = col.get(self.reading) else { return None };
        let (label, unit) = label_unit(path, self.manifest);
        let vals: Vec<f64> = self.members.iter().flat_map(|m| m.readings.get(self.reading).cloned().unwrap_or_default()).collect();
        let typical = vals.iter().fold(0f64, |m, x| m.max(x.abs()));
        let (k, u) = scale(&unit, typical);
        let p = ui.painter_at(rect);
        let mut clicked = None;
        let pad = 14.0;
        let inner = rect.shrink(pad);
        let n_sc = var.len().min(4);
        let top_h = if n_sc > 0 { inner.height() * 0.52 } else { inner.height() };
        let top = Rect::from_min_size(inner.min, vec2(inner.width(), top_h));
        let ax_title = if u.is_empty() { label.clone() } else { format!("{label} ({u})") };
        if vals.is_empty() {
            p.text(rect.center(), egui::Align2::CENTER_CENTER, "No member finished with this reading.", egui::FontId::proportional(15.0), self.muted);
            return None;
        }
        let (lo, hi) = vals.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
        let bnd = band(self.r, path);
        let (mut xlo, mut xhi) = (lo, hi);
        if let Some((a, b)) = bnd {
            xlo = xlo.min(a.unwrap_or(xlo));
            xhi = xhi.max(b.unwrap_or(xhi));
        }
        let span = (xhi - xlo).max(xhi.abs() * 1e-6).max(1e-300);
        xlo -= span * 0.04;
        xhi += span * 0.04;
        let few = vals.len() < 30;
        let title = if few { format!("{ax_title}: every finished member, lowest to highest") } else { format!("{ax_title}: how the {} members spread", vals.len()) };
        p.text(top.min, egui::Align2::LEFT_TOP, title, egui::FontId::proportional(15.0), self.ink);
        let plot = Rect::from_min_max(top.min + vec2(46.0, 30.0), top.max - vec2(8.0, 34.0));
        p.rect_filled(plot, 4.0, self.panel);
        let xmap = |x: f64| plot.left() + ((x - xlo) / (xhi - xlo)) as f32 * plot.width();
        if let Some((a, b)) = bnd {
            let (x0, x1) = (xmap(a.unwrap_or(xlo)), xmap(b.unwrap_or(xhi)));
            p.rect_filled(Rect::from_min_max(pos2(x0, plot.top()), pos2(x1, plot.bottom())), 0.0, BAND);
        }
        for t in ticks(xlo, xhi, 8) {
            let x = xmap(t);
            p.line_segment([pos2(x, plot.bottom()), pos2(x, plot.bottom() + 4.0)], Stroke::new(1.0, self.muted));
            p.text(pos2(x, plot.bottom() + 6.0), egui::Align2::CENTER_TOP, fmt_num(t * k, 4), egui::FontId::proportional(11.5), self.muted);
        }
        p.text(pos2(plot.center().x, plot.bottom() + 20.0), egui::Align2::CENTER_TOP, &ax_title, egui::FontId::proportional(12.0), self.muted);
        let inside = |x: f64| bnd.is_some_and(|(a, b)| a.is_none_or(|a| x >= a) && b.is_none_or(|b| x <= b));
        let hover = ui.input(|i| i.pointer.hover_pos());
        let resp = ui.interact(rect, ui.make_persistent_id("sweep-plot"), Sense::click());
        let click = resp.clicked().then(|| resp.interact_pointer_pos()).flatten();
        let mut tip: Option<(Pos2, String)> = None;
        if few {
            // Sorted strip: each member a dot, lowest at the bottom.
            let mut pts: Vec<(f64, &Member)> = self.members.iter().filter_map(|m| m.readings.get(self.reading).and_then(|v| v.first()).map(|x| (*x, m))).collect();
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n = pts.len().max(1) as f32;
            for (i, (x, m)) in pts.iter().enumerate() {
                let c = pos2(xmap(*x), plot.bottom() - (i as f32 + 0.5) / n * plot.height());
                let sel = self.selected == Some(m.id.as_str());
                p.line_segment([pos2(plot.left(), c.y), c], Stroke::new(1.0, self.grid));
                p.circle_filled(c, if sel { 7.0 } else { 5.5 }, member_color(m));
                if sel {
                    p.circle_stroke(c, 9.0, Stroke::new(2.0, self.ink));
                }
                let near = |q: Pos2| (q - c).length() < 9.0;
                if hover.is_some_and(near) {
                    tip = Some((c, format!("draw {} · {} · {}", m.n, m.id, qty(*x, &unit, typical, 5))));
                }
                if click.is_some_and(near) {
                    clicked = Some(m.id.clone());
                }
            }
        } else {
            // Each bar split by its members' own verdict: green meets, red misses, grey none.
            let tagged: Vec<(f64, Option<bool>)> = self.members.iter().flat_map(|m| m.readings.get(self.reading).into_iter().flatten().map(move |x| (*x, m.meets))).collect();
            let bins = histogram_split(&tagged, ((vals.len() as f64).sqrt().round() as usize).clamp(8, 30));
            let max = bins.iter().map(|b| b.2 + b.3 + b.4).max().unwrap_or(1).max(1) as f32;
            let hpx = |n: usize| n as f32 / max * (plot.height() - 22.0);
            for (a, b, good, bad, none) in &bins {
                let (x0, x1) = (xmap(*a) + 1.0, xmap(*b) - 1.0);
                let mut y = plot.bottom();
                for (n, c) in [(*good, GOOD), (*bad, MISS.gamma_multiply(0.85)), (*none, NEUTRAL)] {
                    if n > 0 {
                        p.rect_filled(Rect::from_min_max(pos2(x0, y - hpx(n)), pos2(x1, y)), 1.0, c);
                        y -= hpx(n);
                    }
                }
                let r = Rect::from_min_max(pos2(x0, y), pos2(x1, plot.bottom()));
                if hover.is_some_and(|q| r.expand2(vec2(0.0, 4.0)).contains(q)) {
                    let verdict = if bnd.is_some() { format!(" ({good} meet, {bad} miss)") } else { String::new() };
                    tip = Some((r.center_top(), format!("{} members between {} and {}{verdict}", good + bad + none, fmt_num(a * k, 4), qty(*b, &unit, typical, 4))));
                }
            }
            let _ = inside;
            for t in ticks(0.0, max as f64, 4).into_iter().filter(|t| t.fract() == 0.0) {
                let y = plot.bottom() - t as f32 / max * (plot.height() - 22.0);
                p.text(pos2(plot.left() - 6.0, y), egui::Align2::RIGHT_CENTER, fmt_num(t, 3), egui::FontId::proportional(11.0), self.muted);
            }
            p.text(pos2(plot.left() - 8.0, plot.top() + 2.0), egui::Align2::RIGHT_TOP, "count", egui::FontId::proportional(11.0), self.muted);
            // Where the selected member sits.
            if let Some(m) = self.members.iter().find(|m| Some(m.id.as_str()) == self.selected) {
                for x in m.readings.get(self.reading).into_iter().flatten() {
                    let xx = xmap(*x);
                    p.line_segment([pos2(xx, plot.top()), pos2(xx, plot.bottom())], Stroke::new(2.0, self.ink));
                }
            }
        }
        // The band's name, under the axis so no bar hides it.
        if let Some((a, b)) = bnd {
            let (x0, x1) = (xmap(a.unwrap_or(xlo)), xmap(b.unwrap_or(xhi)));
            p.line_segment([pos2(x0, plot.bottom() + 1.0), pos2(x1, plot.bottom() + 1.0)], Stroke::new(3.0, GOOD));
            let c = criterion_words(self.r, self.manifest).into_iter().next().unwrap_or_default();
            p.text(pos2(top.right(), top.top() + 2.0), egui::Align2::RIGHT_TOP, format!("green: meets the criterion ({c})"), egui::FontId::proportional(12.0), GOOD);
        }
        // Median, 5 % and 95 % marks.
        let st = &self.r["values"]["stats"][path.as_str()];
        for (key, name) in [("p5", "5 %"), ("p50", "median"), ("p95", "95 %")] {
            if let Some(x) = st[key].as_f64() {
                let xx = xmap(x);
                let dash = if key == "p50" { 1.6 } else { 1.0 };
                p.add(egui::Shape::dashed_line(&[pos2(xx, plot.top() + 18.0), pos2(xx, plot.bottom())], Stroke::new(dash, self.ink), 4.0, 3.0));
                p.text(pos2(xx, plot.top() + 18.0), egui::Align2::CENTER_BOTTOM, name, egui::FontId::proportional(11.0), self.ink);
            }
        }
        // Each reading against each varied input.
        if n_sc > 0 {
            let row = Rect::from_min_max(pos2(inner.left(), top.bottom() + 10.0), inner.max);
            p.text(row.min, egui::Align2::LEFT_TOP, format!("{label} against what was varied (click a dot to open that run)"), egui::FontId::proportional(14.0), self.ink);
            let w = (row.width() - 10.0 * (n_sc as f32 - 1.0)) / n_sc as f32;
            let (ylo, yhi) = (xlo, xhi);
            for (j, vpath) in var.iter().take(n_sc).enumerate() {
                let cell = Rect::from_min_size(pos2(row.left() + j as f32 * (w + 10.0), row.top() + 24.0), vec2(w, row.height() - 24.0));
                let pl = Rect::from_min_max(cell.min + vec2(44.0, 4.0), cell.max - vec2(6.0, 36.0));
                p.rect_filled(pl, 4.0, self.panel);
                let (vl, vu) = label_unit(vpath, self.manifest);
                let xs: Vec<f64> = self.members.iter().filter_map(|m| m.inputs.get(j).copied().flatten()).collect();
                let (mut a, mut b) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
                if !a.is_finite() {
                    continue;
                }
                let sp = (b - a).max(b.abs() * 1e-6).max(1e-300);
                a -= sp * 0.06;
                b += sp * 0.06;
                let vt = a.abs().max(b.abs());
                let (vk, vun) = scale(&vu, vt);
                let xm = |x: f64| pl.left() + ((x - a) / (b - a)) as f32 * pl.width();
                let ym = |y: f64| pl.bottom() - ((y - ylo) / (yhi - ylo)) as f32 * pl.height();
                if let Some((lo, hi)) = bnd {
                    let (y0, y1) = (ym(hi.unwrap_or(yhi)), ym(lo.unwrap_or(ylo)));
                    p.rect_filled(Rect::from_min_max(pos2(pl.left(), y0), pos2(pl.right(), y1)), 0.0, BAND);
                }
                for t in ticks(a, b, ((w / 90.0) as usize).clamp(2, 6)) {
                    let x = xm(t);
                    p.text(pos2(x, pl.bottom() + 4.0), egui::Align2::CENTER_TOP, fmt_num(t * vk, 4), egui::FontId::proportional(10.5), self.muted);
                }
                if j == 0 {
                    for t in ticks(ylo, yhi, 4) {
                        p.text(pos2(pl.left() - 5.0, ym(t)), egui::Align2::RIGHT_CENTER, fmt_num(t * k, 4), egui::FontId::proportional(10.5), self.muted);
                    }
                }
                let xt = if vun.is_empty() { vl.clone() } else { format!("{vl} ({vun})") };
                p.text(pos2(pl.center().x, pl.bottom() + 18.0), egui::Align2::CENTER_TOP, xt, egui::FontId::proportional(11.5), self.muted);
                let mut sel_pt = None;
                for m in self.members {
                    let (Some(Some(x)), Some(ys)) = (m.inputs.get(j), m.readings.get(self.reading)) else { continue };
                    for y in ys {
                        let c = pos2(xm(*x), ym(*y));
                        p.circle_filled(c, 2.6, member_color(m).gamma_multiply(0.85));
                        if self.selected == Some(m.id.as_str()) {
                            sel_pt = Some(c);
                        }
                        let near = |q: Pos2| (q - c).length() < 5.0;
                        if hover.is_some_and(near) {
                            tip = Some((c, format!("draw {} · {} · {} at {}", m.n, m.id, qty(*y, &unit, typical, 5), qty(*x, &vu, vt, 4))));
                        }
                        if click.is_some_and(near) && clicked.is_none() {
                            clicked = Some(m.id.clone());
                        }
                    }
                }
                if let Some(c) = sel_pt {
                    p.circle_stroke(c, 6.0, Stroke::new(2.0, self.ink));
                }
            }
        }
        if let Some((at, text)) = tip {
            let f = egui::FontId::proportional(12.0);
            let g = p.layout_no_wrap(text, f, self.ink);
            let r = Rect::from_min_size(at + vec2(10.0, -28.0), g.size() + vec2(12.0, 8.0));
            let r = r.translate(vec2((rect.right() - r.right()).min(0.0), 0.0));
            p.rect_filled(r, 4.0, self.panel.gamma_multiply(1.0).to_opaque());
            p.rect_stroke(r, 4.0, Stroke::new(1.0, self.muted), egui::StrokeKind::Inside);
            p.galley(r.min + vec2(6.0, 4.0), g, self.ink);
        }
        clicked.filter(|id| !id.is_empty())
    }
}

/// The sweep in the inspector: its question, the share meeting the criterion, failed members,
/// each reading's statistics. Returns a member clicked.
pub fn inspector(ui: &mut egui::Ui, r: &Value, manifest: Option<&Value>, members: &[Member], pal: &present::Palette) -> Option<String> {
    let mut clicked = None;
    let v = &r["values"];
    let spec = &r["inputs"];
    // The question.
    egui::Frame::new().fill(pal.card).inner_margin(egui::Margin::symmetric(12, 10)).corner_radius(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let col = collected(r);
        let readings: Vec<String> = col.iter().map(|c| label_unit(c, manifest).0.to_lowercase()).collect();
        let base = spec["base_run"].as_str().map(|b| format!("{b}'s inputs")).unwrap_or_else(|| "the base inputs".into());
        ui.label(RichText::new(format!("How much does the {} move when these vary around {base}?", readings.join(" and "))).size(14.0).strong().color(pal.ink));
        ui.add_space(4.0);
        for path in varied(r) {
            let (l, u) = label_unit(&path, manifest);
            ui.label(RichText::new(format!("•  {l}: {}", varied_words(spec, &path, &u))).size(12.5).color(pal.ink));
        }
        ui.add_space(4.0);
        let random = spec["random"].as_object().is_some_and(|m| !m.is_empty());
        let mut how = format!("{} members ({})", v["members"], shape(spec));
        if random {
            how += &format!(", seed {}", spec["seed"]);
        }
        ui.label(RichText::new(how).size(12.0).color(pal.muted));
        for c in criterion_words(r, manifest) {
            ui.label(RichText::new(format!("Meets the criterion when: {c}.")).size(12.0).color(pal.muted));
        }
    });
    // The answer to the criterion.
    if let Some(f) = v["criterion"]["fraction"].as_f64() {
        ui.add_space(8.0);
        egui::Frame::new().fill(pal.card).inner_margin(egui::Margin::symmetric(12, 10)).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let c = &v["criterion"];
            ui.label(RichText::new(format!("{} of the members meet the criterion", pct(f))).size(16.0).strong().color(pal.ink));
            ui.label(RichText::new(format!("{} of {} judged", c["meeting"], c["judged"])).size(12.5).color(pal.muted));
            if let Some((a, b)) = c["fraction_ci95"].as_array().and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))) {
                ui.label(RichText::new(format!("95 % interval: {} to {} (the share a much larger sample would likely give)", pct(a), pct(b))).size(12.5).color(pal.ink));
            }
            if let Some(fa) = c["fraction_of_all"].as_f64().filter(|fa| (fa - f).abs() > 1e-12) {
                ui.label(RichText::new(format!("{} if the members that did not finish count as failing", pct(fa))).size(12.0).color(pal.muted));
            }
        });
    }
    // Members that did not finish.
    let failed: Vec<&Member> = members.iter().filter(|m| !m.ok).collect();
    if !failed.is_empty() {
        ui.add_space(8.0);
        egui::Frame::new().fill(pal.bad_fill).inner_margin(10).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("{} of {} members did not finish", failed.len(), members.len())).size(14.5).strong().color(pal.bad));
            ui.label(RichText::new("They are counted, not dropped. Click one to read why.").size(12.0).color(pal.ink));
            for m in failed.iter().take(20) {
                let text = format!("draw {} {}: {}", m.n, if m.id.is_empty() { "(no run)" } else { &m.id }, m.error.as_deref().unwrap_or("did not finish"));
                let t: String = text.chars().take(120).collect();
                if ui.add(egui::Label::new(RichText::new(t).size(12.0).color(pal.bad)).wrap().sense(Sense::click())).clicked() && !m.id.is_empty() {
                    clicked = Some(m.id.clone());
                }
            }
            if failed.len() > 20 {
                ui.label(RichText::new(format!("and {} more (open the runs on the left)", failed.len() - 20)).size(12.0).color(pal.muted));
            }
        });
    }
    // Each collected reading.
    for path in collected(r) {
        let st = &v["stats"][path.as_str()];
        if !st.is_object() {
            continue;
        }
        let (l, u) = label_unit(&path, manifest);
        let t = st["max"].as_f64().unwrap_or(1.0);
        let (_, su) = scale(&u, t);
        section(ui, &if su.is_empty() { l.clone() } else { format!("{l} ({su})") }, pal);
        stats_grid(ui, st, &u, t, pal, ("lowest", "highest"));
        if st["missing"].as_u64().unwrap_or(0) > 0 {
            ui.label(RichText::new(format!("{} finished members gave no {}", st["missing"], l.to_lowercase())).size(12.0).color(pal.bad));
        }
    }
    // What the inputs came out as.
    if let Some(ist) = v["input_stats"].as_object().filter(|m| !m.is_empty()) {
        section(ui, "The varied inputs, as drawn", pal);
        egui::Grid::new("sweep-inputs").num_columns(4).spacing([14.0, 5.0]).show(ui, |ui| {
            for h in ["", "lowest", "mean", "highest"] {
                ui.label(RichText::new(h).size(11.5).color(pal.muted));
            }
            ui.end_row();
            for (path, st) in ist {
                let (l, u) = label_unit(path, manifest);
                let t = st["max"].as_f64().unwrap_or(1.0);
                ui.label(RichText::new(l).size(12.5).color(pal.ink));
                for k in ["min", "mean", "max"] {
                    ui.label(RichText::new(st[k].as_f64().map(|x| qty(x, &u, t, 4)).unwrap_or("-".into())).size(12.5).color(pal.ink));
                }
                ui.end_row();
            }
        });
    }
    for w in v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ui.add_space(4.0);
        egui::Frame::new().fill(pal.warn_fill).inner_margin(8).corner_radius(6.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(w).size(12.5).color(pal.warn));
        });
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Click a dot in the middle, or open the sweep's runs on the left, to see one member. To run the sweep again, ask the AI (bench sweep).").size(11.5).italics().color(pal.muted));
    clicked
}

use egui::RichText;

fn section(ui: &mut egui::Ui, title: &str, pal: &present::Palette) {
    ui.add_space(14.0);
    ui.label(RichText::new(title.to_uppercase()).size(11.0).strong().color(pal.muted));
    ui.add_space(2.0);
}

fn stats_grid(ui: &mut egui::Ui, st: &Value, unit: &str, t: f64, pal: &present::Palette, ends: (&str, &str)) {
    egui::Grid::new(("sweep-stats", st["count"].as_u64(), st["mean"].as_f64().map(f64::to_bits))).num_columns(2).spacing([18.0, 5.0]).show(ui, |ui| {
        for (k, name) in [("min", ends.0), ("p5", "5 % are below"), ("p50", "median"), ("mean", "mean"), ("p95", "95 % are below"), ("max", ends.1), ("sd", "spread (sd)")] {
            if let Some(x) = st[k].as_f64() {
                ui.label(RichText::new(name).size(13.0).color(pal.muted));
                ui.label(RichText::new(qty(x, unit, t, 4)).size(13.5).strong().color(pal.ink));
                ui.end_row();
            }
        }
        if let Some(n) = st["count"].as_u64() {
            ui.label(RichText::new("readings").size(13.0).color(pal.muted));
            ui.label(RichText::new(n.to_string()).size(13.5).color(pal.ink));
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strip_manifest() -> Value {
        json!({"name": "strip", "inputs": {"properties": {"alpha_deg": {"unit": "deg"}, "thickness_m": {"unit": "m"}, "precompressions": {}}},
               "present": {"title": "Clamped strip (exact)", "levers": [{"key": "alpha_deg", "label": "Starting angle α", "unit": "°"}, {"key": "precompressions", "label": "Precompressions Δl/L"}],
                           "tables": [{"key": "cases", "columns": [{"key": "natural_frequency_Hz", "label": "Frequency", "unit": "Hz", "digits": 4}]}]}})
    }

    fn a_sweep() -> Value {
        json!({"id": "r0010", "kind": "sweep", "instrument": "sweep", "of": "strip", "status": "ok", "members": ["r0012", "r0011", "r0013"],
               "inputs": {"base_run": "r0001", "count": 3, "seed": 1, "grid": {}, "random": {"thickness_m": {"normal": [8e-5, 1e-6]}},
                          "within": [{"path": "cases.*.natural_frequency_Hz", "min": 24.18, "max": 25.16}]},
               "values": {"collected": ["cases.*.natural_frequency_Hz"], "varied": ["thickness_m"], "members": 3, "completed": 2, "failed": 1,
                          "criterion": {"fraction": 0.5, "fraction_ci95": [0.0945, 0.9055], "fraction_of_all": 0.333, "meeting": 1, "judged": 2},
                          "stats": {"cases.*.natural_frequency_Hz": {"p5": 23.4868, "p95": 26.5736, "max": 27.8}},
                          "table": {"r0011": {"n": 1, "status": "ok", "thickness_m": 8.1e-5, "cases.*.natural_frequency_Hz": 25.0, "meets": true},
                                    "r0012": {"n": 2, "status": "ok", "thickness_m": 7.9e-5, "cases.*.natural_frequency_Hz": [23.0, 23.5], "meets": false},
                                    "r0013": {"n": 3, "status": "error", "thickness_m": 7.5e-5, "error": "no resting state"}}}})
    }

    #[test]
    fn a_sweep_is_one_row_and_its_members_fold_under_it() {
        let mut journal = vec![json!({"id": "r0001", "kind": "run", "status": "ok"}), a_sweep()];
        for i in 11..=13 {
            journal.push(json!({"id": format!("r00{i}"), "kind": "run", "status": if i == 13 { "error" } else { "ok" }, "sweep": "r0010"}));
        }
        // A run naming a sweep that is not journalled stays an ordinary row.
        journal.push(json!({"id": "r0020", "kind": "run", "status": "ok", "sweep": "r9999"}));
        let studies = vec![json!({"name": "tol", "runs": ["r0010", "r0011", "r0012", "r0013"]}), json!({"name": "members only", "runs": ["r0011"]})];
        let g = group(&journal, &studies, &|r: &Value| r["status"] == "ok");
        assert_eq!(g.studies[0].2, vec!["r0010"]);
        assert_eq!(g.studies[1].2, vec!["r0010"], "a study holding only members shows their sweep");
        assert_eq!(g.loose, vec!["r0020", "r0001"]);
        // Loose sweeps fold too.
        let g = group(&journal, &[], &|_: &Value| true);
        assert_eq!(g.loose, vec!["r0020", "r0010", "r0001"]);
    }

    #[test]
    fn claims_and_reviews_are_rows_of_the_study_they_name() {
        // studies.json never lists claims or reviews: the record names its study.
        let journal = vec![
            json!({"id": "r0001", "kind": "run", "status": "ok"}),
            json!({"id": "r0002", "kind": "claim", "status": "ok", "study": "Spring"}),
            json!({"id": "r0003", "kind": "review", "status": "ok", "study": "Spring"}),
            json!({"id": "r0004", "kind": "claim", "status": "invalid", "study": "Spring"}),
            json!({"id": "r0005", "kind": "claim", "status": "ok", "study": "Gone"}),
        ];
        let studies = vec![json!({"name": "Spring", "runs": ["r0001"]})];
        let g = group(&journal, &studies, &|r: &Value| r["status"] == "ok");
        assert_eq!(g.studies[0].2, vec!["r0001", "r0002", "r0003"]);
        // A refused claim is not loose either; a claim on a study that is not there stays loose.
        assert_eq!(g.loose, vec!["r0005"]);
    }

    #[test]
    fn members_come_in_draw_order_with_their_readings() {
        let m = members(&a_sweep());
        assert_eq!(m.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["r0011", "r0012", "r0013"]);
        assert_eq!(m[1].readings[0], vec![23.0, 23.5]);
        assert_eq!(m[0].meets, Some(true));
        assert!(!m[2].ok);
        assert_eq!(m[2].error.as_deref(), Some("no resting state"));
        assert_eq!(m[2].inputs[0], Some(7.5e-5));
    }

    #[test]
    fn a_sweep_reads_in_words_and_units() {
        let man = strip_manifest();
        let r = a_sweep();
        assert_eq!(title(&r, Some(&man)), "Tolerance study of Clamped strip: 3 random draws");
        let grid = json!({"kind": "sweep", "of": "strip", "inputs": {"grid": {"a": [1, 2, 3], "b": {"from": 0, "to": 1, "n": 4}}, "random": {}}});
        assert_eq!(title(&grid, Some(&man)), "Grid sweep of Clamped strip: grid 3 × 4");
        assert_eq!(label_unit("cases.*.natural_frequency_Hz", Some(&man)), ("Frequency".into(), "Hz".into()));
        assert_eq!(label_unit("alpha_deg", Some(&man)), ("Starting angle α".into(), "°".into()));
        assert_eq!(label_unit("thickness_m", Some(&man)), ("Thickness".into(), "m".into()));
        assert_eq!(label_unit("precompressions.0", Some(&man)).0, "Precompressions Δl/L, case 1");
        assert_eq!(label_unit("stable_stiffness_N_per_m", None), ("Stable stiffness".into(), "N/m".into()));
        assert_eq!(varied_words(&r["inputs"], "thickness_m", "m"), "normal, mean 80 µm, spread (sd) 1 µm");
        assert_eq!(varied_words(&json!({"grid": {"a": [5.7, 6.0, 6.3]}}), "a", "°"), "3 steps: 5.7°, 6°, 6.3°");
        assert_eq!(criterion_words(&r, Some(&man)), vec!["Frequency between 24.18 and 25.16 Hz"]);
        assert_eq!(line(&r, Some(&man)), "50 % meet the criterion · Frequency 23.49 to 26.57 Hz (5–95 %) · 1 did not finish");
    }

    #[test]
    fn units_scale_to_what_a_person_reads() {
        assert_eq!(qty(8e-5, "m", 8e-5, 3), "80 µm");
        assert_eq!(qty(0.05, "m", 0.05, 3), "50 mm");
        assert_eq!(qty(1.85e11, "Pa", 1.85e11, 3), "185 GPa");
        assert_eq!(qty(0.0167, "kg", 0.0167, 3), "16.7 g");
        assert_eq!(qty(6.0, "°", 6.0, 3), "6°");
        assert_eq!(qty(0.01, "", 0.01, 3), "0.01");
        assert_eq!(pct(0.42), "42 %");
        assert_eq!(pct(0.353736), "35 %");
        assert_eq!(pct(0.004), "0.4 %");
    }

    #[test]
    fn axes_and_bins() {
        assert_eq!(ticks(22.7, 27.9, 6), vec![23.0, 24.0, 25.0, 26.0, 27.0]);
        assert_eq!(ticks(0.0, 1.0, 4), vec![0.0, 0.25, 0.5, 0.75, 1.0]);
        let h = histogram(&[1.0, 2.0, 2.0, 3.0], 2);
        assert_eq!(h.iter().map(|b| b.2).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(h.iter().map(|b| b.2).sum::<usize>(), 4);
        assert!(histogram(&[], 5).is_empty());
        // Split bars add up to what the sweep counted, whatever the bin edges.
        let s = histogram_split(&[(1.0, Some(true)), (1.4, Some(false)), (2.0, Some(true)), (3.0, None)], 2);
        assert_eq!(s.iter().map(|b| b.2).sum::<usize>(), 2);
        assert_eq!((s[0].2, s[0].3, s[1].4), (1, 1, 1));
    }
}
