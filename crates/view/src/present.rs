//! What a person reads about a run. An instrument's manifest may carry a `present` block: a title,
//! a verdict (which reading says pass or fail, which lists the warnings), the key readings with
//! labels, units and digits, the tables, and the few inputs worth changing by hand ("levers").
//! The window draws that and folds everything else (raw readings, every input, files, run
//! bookkeeping) under "Details", which is what the AI works from. An instrument without a
//! `present` block shows its raw readings, as before.
//!
//! ```json
//! "present": {
//!   "title": "Robot arm",
//!   "verdict": {"ok": "all_ok", "warnings": "warnings", "pass": "Passes every check",
//!               "fail": "Fails {n} of its checks", "detail": {"key": "min_torque_margin", "label": "tightest margin", "digits": 3}},
//!   "key": [{"key": "reach_m", "label": "Reach", "unit": "m", "digits": 3}],
//!   "tables": [{"key": "joints", "title": "Joint torque budget", "row": "Joint", "flag": "ok",
//!               "columns": [{"key": "margin", "label": "Margin", "digits": 3}]}],
//!   "levers": [{"key": "payload_kg", "label": "Payload", "unit": "kg"}],
//!   "notes": ["Motor figures are assumptions."]
//! }
//! ```
//! A key may be a dotted path (`joints.J2_shoulder.speed_deg_s`); `scale` multiplies before
//! display (metres shown as millimetres: 1000).

use egui::{Color32, RichText};
use serde_json::{Map, Value};
use std::sync::atomic::{AtomicBool, Ordering};

pub const ACCENT: Color32 = Color32::from_rgb(24, 92, 210);

static DARK: AtomicBool = AtomicBool::new(false);

/// The panels follow the hologram style (dark) when it is on.
pub fn set_dark(on: bool) {
    DARK.store(on, Ordering::Relaxed);
}
pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

static GATE: AtomicBool = AtomicBool::new(false);

/// The dark panels in the Shrine-gate colours (ink, wine, gate red, rose, blush) instead of cyan.
pub fn set_gate(on: bool) {
    GATE.store(on, Ordering::Relaxed);
}
pub fn gate() -> bool {
    dark() && GATE.load(Ordering::Relaxed)
}

/// The fill of the one strong button (Run again).
pub fn button_fill() -> Color32 {
    if gate() { Color32::from_rgb(124, 45, 50) } else { ACCENT }
}

/// The panels' colours, light (studio) or dark (hologram).
#[derive(Clone, Copy)]
pub struct Palette {
    pub ink: Color32,
    pub muted: Color32,
    pub ok: Color32,
    pub bad: Color32,
    pub card: Color32,
    pub ok_fill: Color32,
    pub bad_fill: Color32,
    pub warn_fill: Color32,
    pub warn: Color32,
    /// Behind plots.
    pub panel: Color32,
    pub grid: Color32,
    pub study_fill: Color32,
    pub study_stroke: Color32,
    pub stale_fill: Color32,
    pub stale: Color32,
    pub unknown_fill: Color32,
    pub accent: Color32,
    pub dot: Color32,
}

pub fn pal() -> Palette {
    if gate() {
        Palette {
            ink: Color32::from_rgb(226, 211, 206),
            muted: Color32::from_rgb(160, 128, 130),
            ok: Color32::from_rgb(150, 204, 168),
            bad: Color32::from_rgb(255, 128, 110),
            card: Color32::from_rgb(32, 24, 38),
            ok_fill: Color32::from_rgb(26, 38, 36),
            bad_fill: Color32::from_rgb(84, 26, 32),
            warn_fill: Color32::from_rgb(58, 40, 26),
            warn: Color32::from_rgb(236, 186, 128),
            panel: Color32::from_rgb(20, 20, 34),
            grid: Color32::from_rgb(60, 40, 52),
            study_fill: Color32::from_rgb(26, 21, 34),
            study_stroke: Color32::from_rgb(84, 46, 58),
            stale_fill: Color32::from_rgb(72, 48, 22),
            stale: Color32::from_rgb(236, 186, 128),
            unknown_fill: Color32::from_rgb(44, 36, 48),
            accent: Color32::from_rgb(197, 123, 113),
            dot: Color32::from_rgb(150, 120, 124),
        }
    } else if dark() {
        Palette {
            ink: Color32::from_rgb(200, 247, 255),
            muted: Color32::from_rgb(122, 172, 188),
            ok: Color32::from_rgb(96, 224, 150),
            bad: Color32::from_rgb(255, 118, 100),
            card: Color32::from_rgb(18, 42, 54),
            ok_fill: Color32::from_rgb(14, 50, 38),
            bad_fill: Color32::from_rgb(64, 22, 22),
            warn_fill: Color32::from_rgb(60, 46, 14),
            warn: Color32::from_rgb(255, 200, 120),
            panel: Color32::from_rgb(12, 30, 40),
            grid: Color32::from_rgb(36, 70, 84),
            study_fill: Color32::from_rgb(13, 31, 40),
            study_stroke: Color32::from_rgb(40, 88, 104),
            stale_fill: Color32::from_rgb(86, 60, 10),
            stale: Color32::from_rgb(255, 196, 90),
            unknown_fill: Color32::from_rgb(40, 56, 64),
            accent: Color32::from_rgb(79, 216, 255),
            dot: Color32::from_rgb(110, 150, 165),
        }
    } else {
        Palette {
            ink: Color32::from_rgb(28, 32, 38),
            muted: Color32::from_rgb(112, 118, 128),
            ok: Color32::from_rgb(28, 120, 70),
            bad: Color32::from_rgb(178, 42, 32),
            card: Color32::from_rgb(234, 240, 248),
            ok_fill: Color32::from_rgb(226, 243, 232),
            bad_fill: Color32::from_rgb(252, 232, 228),
            warn_fill: Color32::from_rgb(253, 240, 214),
            warn: Color32::from_rgb(120, 70, 0),
            panel: Color32::from_rgb(250, 250, 249),
            grid: Color32::from_rgb(226, 229, 234),
            study_fill: Color32::from_rgb(244, 246, 249),
            study_stroke: Color32::from_rgb(222, 226, 232),
            stale_fill: Color32::from_rgb(255, 232, 186),
            stale: Color32::from_rgb(140, 84, 0),
            unknown_fill: Color32::from_rgb(230, 232, 236),
            accent: ACCENT,
            dot: Color32::from_rgb(150, 156, 166),
        }
    }
}

/// `x` to `digits` significant figures, plain (no exponent) between 1e-4 and 1e7.
pub fn fmt_num(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return "-".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    let digits = digits.clamp(1, 12);
    let mag = x.abs().log10().floor() as i32;
    if !(-4..7).contains(&mag) {
        return format!("{:.*e}", digits - 1, x);
    }
    let decimals = (digits as i32 - 1 - mag).max(0) as usize;
    // Past the decimal point the format rounds; before it, round to the significant digits here.
    let x = if decimals == 0 {
        let step = 10f64.powi(mag + 1 - digits as i32);
        (x / step).round() * step
    } else {
        x
    };
    let s = format!("{:.*}", decimals, x);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    // Thousands apart for big numbers.
    if mag >= 4 && !s.contains('.') {
        let neg = s.starts_with('-');
        let d: Vec<char> = s.trim_start_matches('-').chars().collect();
        let mut out = String::new();
        for (i, c) in d.iter().enumerate() {
            if i > 0 && (d.len() - i) % 3 == 0 {
                out.push(' ');
            }
            out.push(*c);
        }
        return if neg { format!("-{out}") } else { out };
    }
    s
}

/// A value at a dotted path (`a.b.0.c`).
pub fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, part| match part.parse::<usize>() {
        Ok(i) if v.is_array() => v.get(i),
        _ => v.get(part),
    })
}

/// A cell or a key reading as text, by its spec (`digits`, `scale`, `unit` left to the caller).
pub fn show(v: &Value, spec: &Value) -> String {
    let digits = spec["digits"].as_u64().unwrap_or(4) as usize;
    let scale = spec["scale"].as_f64().unwrap_or(1.0);
    match v {
        Value::Number(n) => fmt_num(n.as_f64().unwrap_or(f64::NAN) * scale, digits),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        Value::Array(a) => a.iter().map(|x| show(x, spec)).collect::<Vec<_>>().join(", "),
        // A few named numbers (fit parameters): "a = 43.4, k = 17.6".
        Value::Object(o) if o.len() <= 8 && o.values().all(|x| !x.is_object() && !x.is_array()) => o.iter().map(|(k, x)| format!("{k} = {}", show(x, spec))).collect::<Vec<_>>().join(", "),
        Value::Object(_) => "...".into(),
    }
}

fn label_unit(spec: &Value) -> String {
    let l = spec["label"].as_str().or(spec["key"].as_str()).unwrap_or("");
    match spec["unit"].as_str() {
        Some(u) => format!("{l} ({u})"),
        None => l.to_string(),
    }
}

/// The verdict line for a run, plain words: (passed?, headline, warnings).
pub fn verdict(present: &Value, values: &Value) -> Option<(bool, String, Vec<String>)> {
    let v = &present["verdict"];
    // "ok": a reading that is true or false, or {"key": ..., "equals": value}.
    let ok = match &v["ok"] {
        Value::String(k) => at(values, k)?.as_bool()?,
        Value::Object(o) => at(values, o.get("key")?.as_str()?)? == o.get("equals")?,
        _ => return None,
    };
    let warnings: Vec<String> = v["warnings"].as_str().and_then(|k| at(values, k)).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let mut head = if ok {
        v["pass"].as_str().unwrap_or("Passes").to_string()
    } else {
        v["fail"].as_str().unwrap_or("Fails {n} checks").replace("{n}", &warnings.len().max(1).to_string())
    };
    if let Some(d) = v.get("detail").filter(|d| d.is_object()) {
        if let Some(x) = d["key"].as_str().and_then(|k| at(values, k)).filter(|x| !x.is_null()) {
            let unit = d["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
            head = format!("{head} - {} {}{unit}", d["label"].as_str().unwrap_or(""), show(x, d));
        }
    }
    Some((ok, head, warnings))
}

/// The verdict card: green or red, the headline, each warning on its own line.
pub fn verdict_card(ui: &mut egui::Ui, present: &Value, values: &Value) {
    let Some((ok, head, warnings)) = verdict(present, values) else { return };
    let p = pal();
    let (fill, ink) = if ok { (p.ok_fill, p.ok) } else { (p.bad_fill, p.bad) };
    egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 10)).corner_radius(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(head).size(15.5).strong().color(ink));
        for w in &warnings {
            ui.add_space(2.0);
            ui.label(RichText::new(format!("•  {w}")).size(12.5).color(p.ink));
        }
    });
}

/// Key readings as a two-column list.
pub fn key_specs(ui: &mut egui::Ui, present: &Value, values: &Value) {
    let Some(keys) = present["key"].as_array().filter(|k| !k.is_empty()) else { return };
    let p = pal();
    egui::Grid::new("key specs").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
        for spec in keys {
            let Some(v) = spec["key"].as_str().and_then(|k| at(values, k)) else { continue };
            ui.label(RichText::new(spec["label"].as_str().unwrap_or("")).size(13.0).color(p.muted));
            let unit = spec["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
            ui.add(egui::Label::new(RichText::new(format!("{}{unit}", show(v, spec))).size(14.0).color(p.ink).strong()).wrap());
            ui.end_row();
        }
    });
}

/// A row's name as the scene names its meshes ("J2_shoulder" is "J2 shoulder").
pub fn row_name(key: &str, row: &Map<String, Value>) -> String {
    row.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| key.replace('_', " "))
}

/// A declared table's rows: an object of rows (named by their keys) or a list of rows (named by
/// their "name"). None when the run has no such reading (the heading is then not drawn).
pub fn table_rows(spec: &Value, values: &Value) -> Option<Vec<(String, Map<String, Value>)>> {
    match spec["key"].as_str().and_then(|k| at(values, k))? {
        Value::Object(o) => Some(o.iter().filter_map(|(k, r)| r.as_object().map(|r| (k.clone(), r.clone()))).collect()),
        Value::Array(a) => Some(a.iter().enumerate().filter_map(|(i, r)| r.as_object().map(|r| ((i + 1).to_string(), r.clone()))).collect()),
        _ => None,
    }
    .filter(|r: &Vec<_>| !r.is_empty())
}

/// Long text cut for a table cell ("1 (no decline past the..."); the whole text is in the row's
/// card when it is picked.
pub const CELL_CHARS: usize = 26;
/// Text for people, clipped to `n` characters: typeset first (x^2 → x², lambda → λ), as on the websites.
pub fn clip(s: &str, n: usize) -> String {
    let s = &invntr_registry_core::typeset::plain_basic(s);
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>().trim_end())
    }
}

/// A row's fields as the table shows them: (label with unit, text in full).
pub fn row_fields(cols: &[Value], row: &Map<String, Value>) -> Vec<(String, String)> {
    cols.iter()
        .filter_map(|c| {
            let k = c["key"].as_str()?;
            let unit = c["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
            let x = row.get(k)?;
            if x.is_null() {
                return None;
            }
            let text = show(x, c);
            Some((c["label"].as_str().unwrap_or(k).to_string(), if x.is_number() { format!("{text}{unit}") } else { text }))
        })
        .collect()
}

/// One declared table. Rows are clickable: returns the clicked row (name, its fields as text).
/// Long text is cut in the cells; the table scrolls sideways with a visible bar when it is wider
/// than the panel; the picked row is shown whole, wrapped, under the table.
pub fn table(ui: &mut egui::Ui, spec: &Value, values: &Value, current: Option<&str>) -> Option<(String, Vec<(String, String)>)> {
    let rows = table_rows(spec, values)?;
    let cols = spec["columns"].as_array().cloned().unwrap_or_default();
    let flag = spec["flag"].as_str();
    let p = pal();
    let mut picked = None;
    let mut clipped = false;
    let out = ui.scope(|ui| {
        ui.style_mut().spacing.scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::horizontal().id_salt(("pt", spec["key"].as_str(), spec["title"].as_str())).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded).show(ui, |ui| {
            egui::Grid::new(("ptable", spec["key"].as_str(), spec["title"].as_str())).striped(true).spacing([14.0, 5.0]).min_col_width(0.0).show(ui, |ui| {
                ui.label(RichText::new(spec["row"].as_str().unwrap_or("")).size(11.5).color(p.muted));
                for c in &cols {
                    ui.label(RichText::new(label_unit(c)).size(11.5).color(p.muted));
                }
                ui.end_row();
                for (rk, row) in &rows {
                    let name = row_name(rk, row);
                    let bad = flag.is_some_and(|f| row.get(f) == Some(&Value::Bool(false)));
                    let text = RichText::new(clip(&name, CELL_CHARS)).size(13.0).color(if bad { p.bad } else { p.ink });
                    if ui.selectable_label(current == Some(name.as_str()), text).on_hover_text("pick it: the whole row below, the part lit in 3D").clicked() {
                        picked = Some((name.clone(), row_fields(&cols, row)));
                    }
                    for c in &cols {
                        let x = c["key"].as_str().and_then(|k| row.get(k)).unwrap_or(&Value::Null);
                        let numeric = x.is_number();
                        let full = show(x, c);
                        let cut = clip(&full, CELL_CHARS);
                        let long = cut != full;
                        clipped |= long;
                        let mut t = RichText::new(cut).size(12.5).color(p.ink);
                        if bad && numeric && c["key"].as_str() == Some("margin") {
                            t = t.color(p.bad).strong();
                        }
                        if numeric {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(t));
                        } else {
                            let r = ui.label(t);
                            if long {
                                r.on_hover_text(full);
                            }
                        }
                    }
                    ui.end_row();
                }
            });
        })
    });
    let sa = out.inner;
    let hidden = sa.content_size.x > sa.inner_rect.width() + 1.0;
    let picked_here = current.and_then(|c| rows.iter().find(|(k, r)| row_name(k, r) == c));
    if hidden || clipped {
        let mut hint = vec![];
        if hidden {
            hint.push("scroll sideways for more columns");
        }
        hint.push("pick a row to read it whole");
        let h = hint.join(" · ");
        let mut c = h.chars();
        ui.label(RichText::new(c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()).size(11.0).color(p.muted));
    }
    if let Some((k, row)) = picked_here {
        row_card(ui, &row_name(k, row), spec["row"].as_str().unwrap_or(""), &row_fields(&cols, row));
    }
    picked
}

/// A picked row in full: each field on its own line, long text wrapped.
pub fn row_card(ui: &mut egui::Ui, name: &str, what: &str, fields: &[(String, String)]) {
    let p = pal();
    ui.add_space(4.0);
    egui::Frame::new().fill(p.card).stroke(egui::Stroke::new(1.0, p.accent)).inner_margin(egui::Margin::symmetric(12, 8)).corner_radius(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let head = if what.is_empty() { name.to_string() } else { format!("{what}: {name}") };
        ui.add(egui::Label::new(RichText::new(head).size(14.0).strong().color(p.ink)).wrap());
        // Short fields side by side, long text below as paragraphs.
        let (short, long): (Vec<_>, Vec<_>) = fields.iter().partition(|(_, v)| v.chars().count() <= 34);
        ui.add_space(3.0);
        egui::Grid::new(("row card", name)).num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
            for (l, v) in short {
                ui.label(RichText::new(l).size(12.0).color(p.muted));
                ui.label(RichText::new(v).size(12.5).color(p.ink));
                ui.end_row();
            }
        });
        for (l, v) in long {
            ui.add_space(4.0);
            ui.label(RichText::new(l).size(12.0).color(p.muted));
            ui.add(egui::Label::new(RichText::new(v).size(12.5).color(p.ink)).wrap());
        }
    });
}

/// The short line under a run in the journal: pass or fail in a few words, else the first key
/// reading.
pub fn journal_line(present: &Value, values: &Value) -> Option<(Option<bool>, String)> {
    let v = &present["verdict"];
    if let Some((ok, _, w)) = verdict(present, values) {
        let line = if ok { v["pass"].as_str().unwrap_or("Passes").to_string() } else { v["fail"].as_str().unwrap_or("Fails").replace("{n}", &w.len().max(1).to_string()) };
        return Some((Some(ok), line));
    }
    let spec = present["key"].as_array()?.first()?;
    let x = at(values, spec["key"].as_str()?)?;
    let unit = spec["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
    Some((None, format!("{} {}{unit}", spec["label"].as_str().unwrap_or(""), show(x, spec))))
}

/// The row named `want` in a declared table, with its fields as the table shows them.
pub fn find_row(present: &Value, values: &Value, want: &str) -> Option<(String, Vec<(String, String)>)> {
    for t in present["tables"].as_array().into_iter().flatten() {
        let cols = t["columns"].as_array().cloned().unwrap_or_default();
        let Some(rows) = table_rows(t, values) else { continue };
        for (k, row) in &rows {
            let name = row_name(k, row);
            if name.eq_ignore_ascii_case(want) {
                return Some((name, row_fields(&cols, row)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_read_like_a_person_wrote_them() {
        assert_eq!(fmt_num(83.792889, 3), "83.8");
        assert_eq!(fmt_num(0.000102928, 3), "0.000103");
        assert_eq!(fmt_num(1.36, 3), "1.36");
        assert_eq!(fmt_num(200.0, 3), "200");
        assert_eq!(fmt_num(68_900_000_000.0, 3), "6.89e10");
        assert_eq!(fmt_num(123_456.0, 3), "123 000");
        assert_eq!(fmt_num(-2.5, 2), "-2.5");
        assert_eq!(fmt_num(f64::NAN, 3), "-");
    }

    #[test]
    fn the_verdict_says_how_many_fail_and_the_tightest_margin() {
        let p = json!({"verdict": {"ok": "all_ok", "warnings": "warnings", "pass": "Passes", "fail": "Fails {n} checks", "detail": {"key": "m", "label": "tightest", "digits": 3}}});
        let (ok, head, w) = verdict(&p, &json!({"all_ok": false, "warnings": ["a", "b"], "m": 1.4712})).unwrap();
        assert!(!ok);
        assert_eq!(head, "Fails 2 checks - tightest 1.47");
        assert_eq!(w.len(), 2);
        assert!(verdict(&json!({}), &json!({"all_ok": true})).is_none());
        let fea = json!({"verdict": {"ok": {"key": "s.status", "equals": "converged"}, "pass": "Converged", "fail": "Not converged"}});
        assert!(verdict(&fea, &json!({"s": {"status": "converged"}})).unwrap().0);
        assert!(!verdict(&fea, &json!({"s": {"status": "notConverged"}})).unwrap().0);
    }

    #[test]
    fn paths_and_scales() {
        let v = json!({"joints": {"J2": {"speed": 48.0}}, "list": [1.0, 2.0]});
        assert_eq!(at(&v, "joints.J2.speed"), Some(&json!(48.0)));
        assert_eq!(at(&v, "list.1"), Some(&json!(2.0)));
        assert_eq!(show(&json!(0.00098), &json!({"scale": 1000, "digits": 2})), "0.98");
    }

    #[test]
    fn wide_tables_cut_long_text_and_keep_it_for_the_picked_row() {
        assert_eq!(clip("steel, hardened and ground", 26), "steel, hardened and ground");
        assert_eq!(clip("1 (no decline past the test's life: a true endurance limit)", 12), "1 (no decli…");
        let spec = json!({"key": "factors", "row": "Factor", "columns": [{"key": "value", "label": "Factor", "digits": 3}, {"key": "source", "label": "Source"}, {"key": "mass_g", "label": "Mass", "unit": "g", "digits": 3}]});
        let values = json!({"factors": {"life": {"value": 1.0, "source": "a long source text that goes on", "mass_g": 16.5552}}});
        let rows = table_rows(&spec, &values).unwrap();
        assert_eq!(row_fields(spec["columns"].as_array().unwrap(), &rows[0].1), vec![("Factor".to_string(), "1".to_string()), ("Source".into(), "a long source text that goes on".into()), ("Mass".into(), "16.6 g".into())]);
        // No reading, no table (and no heading).
        assert!(table_rows(&json!({"key": "values"}), &values).is_none());
        assert!(find_row(&json!({"tables": [spec]}), &values, "LIFE").is_some());
    }
}
