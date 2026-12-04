//! Studies to and from JSON, and tables from CSV. Reading is strict: what it does not understand
//! is an error that names the place.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{Flow, Locations, MAX_FLOWS, MAX_JSON, MAX_NAMES, MAX_TEXT, Study, key};

type Parsed<T> = Result<T, String>;

fn object<'a>(v: &'a Value, at: &str, known: &[&str]) -> Parsed<&'a Map<String, Value>> {
    let o = v.as_object().ok_or_else(|| format!("{at} must be an object"))?;
    match o.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("{at}: unknown key `{k}` (known: {})", known.join(", "))),
        None => Ok(o),
    }
}

/// A name: 1 to [`MAX_TEXT`] characters without control characters.
fn name(v: &Value, at: &str) -> Parsed<String> {
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if s.is_empty() || s.chars().count() > MAX_TEXT || s.chars().any(char::is_control) {
        return Err(format!("{at} must be a name of 1 to {MAX_TEXT} characters"));
    }
    Ok(s)
}

fn unit(o: &Map<String, Value>, at: &str) -> Parsed<String> {
    match o.get("unit") {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) if s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control) => Ok(s.trim().to_string()),
        Some(_) => Err(format!("{at}.unit must be text of at most {MAX_TEXT} characters")),
    }
}

/// A flow or a distance: a finite number, zero or more.
fn amount(v: &Value, at: &str) -> Parsed<f64> {
    v.as_f64().filter(|x| x.is_finite() && *x >= 0.0 && *x <= 1e15).ok_or_else(|| format!("{at} must be a number, zero or more"))
}

/// A square table with one name per row and column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Matrix {
    pub names: Vec<String>,
    pub values: Vec<Vec<f64>>,
}

impl Matrix {
    /// Why this is not a table a study can use, if it is not.
    pub fn check(&self, at: &str) -> Parsed<()> {
        let n = self.names.len();
        if n == 0 || n > MAX_NAMES {
            return Err(format!("{at} takes 1 to {MAX_NAMES} names"));
        }
        let mut seen = std::collections::BTreeSet::new();
        if let Some(dup) = self.names.iter().find(|x| !seen.insert(key(x))) {
            return Err(format!("{at}: the name \"{dup}\" is used twice"));
        }
        if self.values.len() != n || self.values.iter().any(|row| row.len() != n) {
            return Err(format!("{at}: the values must be {n} rows of {n} numbers, one per name"));
        }
        Ok(())
    }

    fn from_json(v: &Value, at: &str) -> Parsed<Matrix> {
        let o = object(v, at, &["names", "values", "unit"])?;
        let names = o.get("names").and_then(Value::as_array).ok_or_else(|| format!("{at}.names (a list of names) is required"))?;
        if names.len() > MAX_NAMES {
            return Err(format!("{at} takes 1 to {MAX_NAMES} names"));
        }
        let names: Vec<String> = names.iter().enumerate().map(|(i, v)| name(v, &format!("{at}.names[{i}]"))).collect::<Parsed<_>>()?;
        let rows = o.get("values").and_then(Value::as_array).ok_or_else(|| format!("{at}.values (rows of numbers) is required"))?;
        let mut values = Vec::with_capacity(rows.len().min(MAX_NAMES));
        for (i, row) in rows.iter().take(MAX_NAMES + 1).enumerate() {
            let row = row.as_array().ok_or_else(|| format!("{at}.values[{i}] must be a row of numbers"))?;
            values.push(
                row.iter()
                    .take(MAX_NAMES + 1)
                    .enumerate()
                    .map(|(j, v)| amount(v, &format!("{at}.values[{i}][{j}]")))
                    .collect::<Parsed<Vec<f64>>>()?,
            );
        }
        let m = Matrix { names, values };
        m.check(at)?;
        Ok(m)
    }

    /// The table's entries above zero as flows.
    pub fn flows(&self) -> Vec<Flow> {
        let mut out = Vec::new();
        for (i, row) in self.values.iter().enumerate() {
            for (j, v) in row.iter().enumerate().filter(|(_, v)| **v > 0.0) {
                if let (Some(from), Some(to)) = (self.names.get(i), self.names.get(j)) {
                    out.push(Flow { from: from.clone(), to: to.clone(), value: *v });
                }
            }
        }
        out
    }
}

/// Split one CSV line into fields; a field in double quotes may hold commas and doubled quotes.
fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            ('"', _) => quoted = !quoted,
            (',' | ';' | '\t', false) => out.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    out.push(field);
    out.into_iter().map(|f| f.trim().to_string()).collect()
}

/// Read a square table from CSV text: a header row of names, then one row per name that starts
/// with its name. The first cell is ignored. Fields are parted by commas, semicolons or tabs.
pub fn csv_matrix(text: &str) -> Parsed<Matrix> {
    if text.len() > MAX_JSON {
        return Err(format!("a table is at most {MAX_JSON} bytes"));
    }
    let mut lines = text.lines().map(|l| l.trim_start_matches('\u{feff}')).filter(|l| !l.trim().is_empty());
    let header = csv_fields(lines.next().ok_or("the table is empty")?);
    let names: Vec<String> = header.into_iter().skip(1).collect();
    if names.len() > MAX_NAMES {
        return Err(format!("a table takes 1 to {MAX_NAMES} names"));
    }
    let mut rows = Vec::new();
    let mut values = Vec::new();
    for (n, line) in lines.take(MAX_NAMES + 1).enumerate() {
        let fields = csv_fields(line);
        let mut it = fields.into_iter();
        rows.push(it.next().unwrap_or_default());
        let row: Parsed<Vec<f64>> = it
            .enumerate()
            .map(|(j, f)| {
                let at = format!("row {} column {}", n + 2, j + 2);
                let v = if f.is_empty() { Some(0.0) } else { f.replace(' ', "").parse::<f64>().ok() };
                v.filter(|x| x.is_finite() && *x >= 0.0 && *x <= 1e15).ok_or_else(|| format!("{at}: \"{f}\" is not a number, zero or more"))
            })
            .collect();
        values.push(row?);
    }
    if rows.iter().map(|r| key(r)).ne(names.iter().map(|c| key(c))) {
        return Err("the row names must be the column names, in the same order".into());
    }
    let m = Matrix { names, values };
    m.check("the table")?;
    Ok(m)
}

/// `flows`: a list of `{from, to, value}` or `[from, to, value]`, or a table `{names, values}`.
fn flows(v: &Value, at: &str) -> Parsed<Vec<Flow>> {
    let list = match v {
        Value::Array(a) => a,
        _ => return Ok(Matrix::from_json(v, at)?.flows()),
    };
    if list.len() > MAX_FLOWS {
        return Err(format!("{at} takes at most {MAX_FLOWS} flows"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, f) in list.iter().enumerate() {
        let at = format!("{at}[{i}]");
        let (from, to, value) = match f {
            Value::Array(t) => match t.as_slice() {
                [from, to, value] => (from, to, value),
                _ => return Err(format!("{at} must be [from, to, value]")),
            },
            _ => {
                let o = object(f, &at, &["from", "to", "value"])?;
                let part = |k: &str| o.get(k).ok_or_else(|| format!("{at}.{k} is required"));
                (part("from")?, part("to")?, part("value")?)
            }
        };
        let flow =
            Flow { from: name(from, &format!("{at}.from"))?, to: name(to, &format!("{at}.to"))?, value: amount(value, &format!("{at}.value"))? };
        if key(&flow.from) == key(&flow.to) {
            return Err(format!("{at}: a flow runs between two different things"));
        }
        out.push(flow);
    }
    Ok(out)
}

impl Locations {
    /// Read locations: `{names, values, unit?}`, the values being the distances.
    pub fn from_json(v: &Value, at: &str) -> Parsed<Locations> {
        let m = Matrix::from_json(v, at)?;
        let unit = unit(v.as_object().ok_or_else(|| format!("{at} must be an object"))?, at)?;
        Ok(Locations { names: m.names, distances: m.values, unit })
    }

    pub fn to_json(&self) -> Value {
        json!({ "names": self.names, "values": self.distances, "unit": self.unit })
    }
}

impl Study {
    /// Read a study: `{unit?, flows, locations?, assignment?}`.
    pub fn from_json(v: &Value) -> Parsed<Study> {
        let o = object(v, "the study", &["unit", "flows", "locations", "assignment"])?;
        let mut study = Study { unit: unit(o, "the study")?, ..Study::default() };
        if let Some(f) = o.get("flows").filter(|f| !f.is_null()) {
            study.flows = flows(f, "flows")?;
        }
        if study.names().len() > MAX_NAMES {
            return Err(format!("a study names at most {MAX_NAMES} things"));
        }
        if let Some(l) = o.get("locations").filter(|l| !l.is_null()) {
            study.locations = Some(Locations::from_json(l, "locations")?);
        }
        if let Some(a) = o.get("assignment").filter(|a| !a.is_null() && a.as_object().is_none_or(|o| !o.is_empty())) {
            study.assign(a)?;
        }
        Ok(study)
    }

    /// Replace the assignment: `{thing: location, …}`. Every location must be one of the
    /// study's, and no two things share one.
    pub fn assign(&mut self, v: &Value) -> Parsed<()> {
        let locations = self.locations.as_ref().ok_or("an assignment needs locations first")?;
        let o = v
            .as_object()
            .filter(|o| o.len() <= MAX_NAMES)
            .ok_or_else(|| format!("the assignment must be an object of at most {MAX_NAMES} things, each with its location"))?;
        let mut out = BTreeMap::new();
        let mut taken = BTreeMap::new();
        for (thing, at) in o {
            let thing = name(&json!(thing), "a thing in the assignment")?;
            let at = name(at, &format!("the location of \"{thing}\""))?;
            let index = locations.index(&at).ok_or_else(|| format!("\"{thing}\": no location \"{at}\""))?;
            if let Some(other) = taken.insert(index, thing.clone()) {
                return Err(format!("\"{other}\" and \"{thing}\" are both at \"{at}\""));
            }
            if out.insert(thing.clone(), locations.names.get(index).cloned().unwrap_or(at)).is_some() {
                return Err(format!("\"{thing}\" is assigned twice"));
            }
        }
        self.assignment = out;
        Ok(())
    }

    /// Read a study from JSON text; no text is an empty study.
    pub fn from_text(text: &str) -> Parsed<Study> {
        if text.len() > MAX_JSON {
            return Err(format!("a study is at most {MAX_JSON} bytes of JSON"));
        }
        if text.trim().is_empty() {
            return Ok(Study::default());
        }
        Study::from_json(&serde_json::from_str::<Value>(text).map_err(|e| format!("not JSON: {e}"))?)
    }

    pub fn to_json(&self) -> Value {
        let flows: Vec<Value> = self.flows.iter().map(|f| json!({ "from": f.from, "to": f.to, "value": f.value })).collect();
        json!({
            "unit": self.unit,
            "flows": flows,
            "locations": self.locations.as_ref().map(Locations::to_json),
            "assignment": self.assignment,
        })
    }

    /// The study as JSON text; empty for an empty study.
    pub fn to_text(&self) -> String {
        if self.is_empty() { String::new() } else { self.to_json().to_string() }
    }
}
