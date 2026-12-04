//! An instrument's `present` block read as text, for reports. The format is documented in
//! `crates/view/src/present.rs` (the window's reader); these are the same rules without egui, so a
//! report says what the window says.

use serde_json::{Map, Value};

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
    let x = if decimals == 0 {
        let step = 10f64.powi(mag + 1 - digits as i32);
        (x / step).round() * step
    } else {
        x
    };
    let s = format!("{:.*}", decimals, x);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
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

/// A value at a dotted path (`a.b.0.c`); a key that itself holds dots is tried whole first.
pub fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    if let Some(x) = v.get(path) {
        return Some(x);
    }
    path.split('.').try_fold(v, |v, part| match part.parse::<usize>() {
        Ok(i) if v.is_array() => v.get(i),
        _ => v.get(part),
    })
}

/// A cell or key reading as text, by its spec (`digits`, `scale`).
pub fn show(v: &Value, spec: &Value) -> String {
    let digits = spec["digits"].as_u64().unwrap_or(4) as usize;
    let scale = spec["scale"].as_f64().unwrap_or(1.0);
    match v {
        Value::Number(n) => fmt_num(n.as_f64().unwrap_or(f64::NAN) * scale, digits),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        Value::Array(a) => a.iter().map(|x| show(x, spec)).collect::<Vec<_>>().join(", "),
        Value::Object(o) if o.len() <= 8 && o.values().all(|x| !x.is_object() && !x.is_array()) => o.iter().map(|(k, x)| format!("{k} = {}", show(x, spec))).collect::<Vec<_>>().join(", "),
        Value::Object(_) => "...".into(),
    }
}

pub fn label_unit(spec: &Value) -> String {
    let l = spec["label"].as_str().or(spec["key"].as_str()).unwrap_or("");
    match spec["unit"].as_str() {
        Some(u) => format!("{l} ({u})"),
        None => l.to_string(),
    }
}

/// The verdict: (passed?, headline, warnings), as the window's verdict card says it.
pub fn verdict(present: &Value, values: &Value) -> Option<(bool, String, Vec<String>)> {
    let v = &present["verdict"];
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

/// The one-line summary the window's journal shows: the verdict, else the first key figure.
pub fn journal_line(present: &Value, values: &Value) -> Option<String> {
    if let Some((_, head, _)) = verdict(present, values) {
        return Some(head);
    }
    let spec = present["key"].as_array()?.first()?;
    let x = at(values, spec["key"].as_str()?)?;
    let unit = spec["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
    Some(format!("{} {}{unit}", spec["label"].as_str().unwrap_or(""), show(x, spec)))
}

/// A row's name as the window shows it ("J2_shoulder" is "J2 shoulder").
pub fn row_name(key: &str, row: &Map<String, Value>) -> String {
    row.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| key.replace('_', " "))
}

/// The rows of a declared table: an object of rows (named by key) or a list (named 1, 2, ...).
pub fn rows(spec: &Value, values: &Value) -> Option<Vec<(String, Map<String, Value>)>> {
    Some(match spec["key"].as_str().and_then(|k| at(values, k))? {
        Value::Object(o) => o.iter().filter_map(|(k, r)| r.as_object().map(|r| (row_name(k, r), r.clone()))).collect(),
        Value::Array(a) => a.iter().enumerate().filter_map(|(i, r)| r.as_object().map(|r| (row_name(&(i + 1).to_string(), r), r.clone()))).collect(),
        _ => return None,
    })
}
