//! Rule sets to and from JSON. Reading is strict: a key it does not know or a value of the wrong
//! kind is an error that names the place, so a slip in a rule never checks as something else.

use bench_mason_scene::Kind;
use serde_json::{Map, Value, json};

use crate::{Capacity, LengthUnit, MAX_JSON, MAX_RULES, MAX_TEXT, Measure, Per, PerOf, Rule, RuleKind, RuleSet, Selector, Target, VolumeUnit};

/// The largest length a rule may ask for, in metres.
const MAX_LENGTH: f64 = 1_000_000.0;

type Parsed<T> = Result<T, String>;

/// A JSON object whose keys are all among `known`.
fn object<'a>(v: &'a Value, at: &str, known: &[&str]) -> Parsed<&'a Map<String, Value>> {
    let o = v.as_object().ok_or_else(|| format!("{at} must be an object"))?;
    match o.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("{at}: unknown key `{k}` (known: {})", known.join(", "))),
        None => Ok(o),
    }
}

/// An optional text of at most [`MAX_TEXT`] characters, without control characters.
fn text(o: &Map<String, Value>, key: &str, at: &str) -> Parsed<String> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) if s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control) => Ok(s.trim().to_string()),
        Some(_) => Err(format!("{at}.{key} must be text of at most {MAX_TEXT} characters")),
    }
}

fn number(o: &Map<String, Value>, key: &str, at: &str, lo: f64, hi: f64) -> Parsed<f64> {
    o.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && (lo..=hi).contains(v))
        .ok_or_else(|| format!("{at}.{key} must be a number from {lo} to {hi}"))
}

fn unit(o: &Map<String, Value>, at: &str) -> Parsed<LengthUnit> {
    o.get("unit").and_then(Value::as_str).and_then(LengthUnit::parse).ok_or_else(|| format!("{at}.unit must be m, mm, cm, ft or in"))
}

/// A length and its unit; the length is at most [`MAX_LENGTH`] metres.
fn length(o: &Map<String, Value>, key: &str, at: &str) -> Parsed<(f64, LengthUnit)> {
    let u = unit(o, at)?;
    Ok((number(o, key, at, 0.0, MAX_LENGTH / u.metres())?, u))
}

fn selector(v: Option<&Value>, at: &str) -> Parsed<Selector> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(Selector::default()) };
    let o = object(v, at, &["kind", "name", "props"])?;
    let kind = match o.get("kind") {
        None | Some(Value::Null) => None,
        Some(k) => Some(
            k.as_str().and_then(Kind::parse).ok_or_else(|| format!("{at}.kind must be building, machine, storage, handling, yard or containment"))?,
        ),
    };
    let name = Some(text(o, "name", at)?).filter(|n| !n.is_empty());
    let mut props = std::collections::BTreeMap::new();
    if let Some(p) = o.get("props").filter(|p| !p.is_null()) {
        let p = p.as_object().filter(|p| p.len() <= 20).ok_or_else(|| format!("{at}.props must be an object of at most 20 properties"))?;
        for key in p.keys() {
            let pattern = text(p, key, &format!("{at}.props"))?;
            if pattern.is_empty() {
                return Err(format!("{at}.props.{key} must be a pattern for the value (\"*\" for any)"));
            }
            props.insert(bench_mason_scene::site::prop_key(key), pattern);
        }
    }
    Ok(Selector { kind, name, props })
}

fn target(v: &Value, at: &str) -> Parsed<Target> {
    match v.as_str() {
        Some(s) if s.trim().eq_ignore_ascii_case("boundary") => Ok(Target::Boundary),
        Some(_) => Err(format!("{at} must be \"boundary\" or a selector such as {{\"kind\": \"building\"}}")),
        None => selector(Some(v), at).map(Target::Items),
    }
}

/// `to`: one target or a list of them.
fn targets(o: &Map<String, Value>, at: &str) -> Parsed<Vec<Target>> {
    let list = match o.get("to") {
        Some(Value::Array(a)) if !a.is_empty() && a.len() <= 100 => a.iter().enumerate().map(|(n, v)| target(v, &format!("{at}.to[{n}]"))).collect(),
        Some(Value::Array(_)) => Err(format!("{at}.to takes 1 to 100 targets")),
        Some(v) if !v.is_null() => target(v, &format!("{at}.to")).map(|t| vec![t]),
        _ => Err(format!("{at}.to (\"boundary\", a selector, or a list of them) is required")),
    }?;
    Ok(list)
}

fn measure(o: &Map<String, Value>, at: &str) -> Parsed<Measure> {
    match o.get("measure").map(|v| v.as_str().map(|s| s.trim().to_ascii_lowercase())) {
        None => Ok(Measure::Edge),
        Some(Some(s)) if s == "edge" => Ok(Measure::Edge),
        Some(Some(s)) if s == "centre" || s == "center" => Ok(Measure::Centre),
        Some(_) => Err(format!("{at}.measure must be \"edge\" or \"centre\"")),
    }
}

/// A factor: a number, or a fraction as text (`"1/6"`).
fn factor(v: &Value, at: &str) -> Parsed<f64> {
    let fraction = |s: &str| {
        let (a, b) = s.split_once('/')?;
        Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?)
    };
    let f = match v {
        Value::String(s) => fraction(s).or_else(|| s.trim().parse().ok()),
        v => v.as_f64(),
    };
    f.filter(|f| f.is_finite() && *f > 0.0 && *f <= 1000.0).ok_or_else(|| format!("{at} must be a number above 0, or a fraction such as \"1/6\""))
}

/// `per`: `{factor, of}`.
fn per(o: &Map<String, Value>, at: &str) -> Parsed<Option<Per>> {
    let Some(v) = o.get("per").filter(|v| !v.is_null()) else { return Ok(None) };
    let at = format!("{at}.per");
    let p = object(v, &at, &["factor", "of"])?;
    let names = PerOf::ALL.map(PerOf::id).join(", ");
    let of = p.get("of").and_then(Value::as_str).and_then(|t| PerOf::ALL.into_iter().find(|x| x.id().eq_ignore_ascii_case(t.trim())));
    Ok(Some(Per {
        factor: factor(p.get("factor").unwrap_or(&Value::Null), &format!("{at}.factor"))?,
        of: of.ok_or_else(|| format!("{at}.of must be one of: {names}"))?,
    }))
}

fn volume_unit(o: &Map<String, Value>, at: &str) -> Parsed<VolumeUnit> {
    o.get("unit").and_then(Value::as_str).and_then(VolumeUnit::parse).ok_or_else(|| format!("{at}.unit must be m3, l, ft3, gal or bbl"))
}

/// `capacity`: `{prop, unit}`.
fn capacity(o: &Map<String, Value>, at: &str) -> Parsed<Option<Capacity>> {
    let Some(v) = o.get("capacity").filter(|v| !v.is_null()) else { return Ok(None) };
    let at = format!("{at}.capacity");
    let c = object(v, &at, &["prop", "unit"])?;
    let prop = bench_mason_scene::site::prop_key(&text(c, "prop", &at)?);
    if prop.is_empty() {
        return Err(format!("{at}.prop (the property that holds each item's capacity) is required"));
    }
    Ok(Some(Capacity { prop, unit: volume_unit(c, &at)? }))
}

/// An optional count: a whole number from 0 to a million.
fn count(o: &Map<String, Value>, key: &str, at: &str) -> Parsed<Option<f64>> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => number(o, key, at, 0.0, 1e6).map(Some),
    }
}

/// The keys every rule has.
const COMMON: [&str; 4] = ["id", "type", "citation", "note"];

fn keys(own: &[&'static str]) -> Vec<&'static str> {
    COMMON.iter().chain(own).copied().collect()
}

fn containment(o: &Map<String, Value>, at: &str) -> Parsed<RuleKind> {
    let factor = match o.get("factor") {
        None | Some(Value::Null) => 1.0,
        Some(v) => factor(v, &format!("{at}.factor"))?,
    };
    let mut items = selector(o.get("items"), &format!("{at}.items"))?;
    // A containment rule is about containments, whatever else the selector says.
    items.kind = Some(Kind::Containment);
    Ok(RuleKind::Containment {
        items,
        holds: selector(o.get("holds"), &format!("{at}.holds"))?,
        capacity: capacity(o, at)?,
        factor,
        unit: volume_unit(o, at)?,
    })
}

fn kind(v: &Value, at: &str) -> Parsed<RuleKind> {
    let type_id = v.get("type").and_then(Value::as_str).map(|t| t.trim().to_ascii_lowercase());
    let o = |own: &[&'static str]| object(v, at, &keys(own));
    match type_id.as_deref() {
        Some("separation") => {
            let o = o(&["from", "to", "min", "unit", "measure", "per"])?;
            let per = per(o, at)?;
            // With `per`, `min` is a floor and may be left out.
            let (min, unit) = if per.is_some() && o.get("min").is_none_or(Value::is_null) { (0.0, unit(o, at)?) } else { length(o, "min", at)? };
            let from = selector(o.get("from"), &format!("{at}.from"))?;
            Ok(RuleKind::Separation { from, to: targets(o, at)?, min, unit, measure: measure(o, at)?, per })
        }
        Some("setback") => {
            let o = o(&["items", "min", "unit"])?;
            let (min, unit) = length(o, "min", at)?;
            Ok(RuleKind::Setback { items: selector(o.get("items"), &format!("{at}.items"))?, min, unit })
        }
        Some("no-overlap") => Ok(RuleKind::NoOverlap { items: selector(o(&["items"])?.get("items"), &format!("{at}.items"))? }),
        Some("clearance") => Ok(RuleKind::Clearance { items: selector(o(&["items"])?.get("items"), &format!("{at}.items"))? }),
        Some("coverage") => Ok(RuleKind::Coverage { max: number(o(&["max"])?, "max", at, 0.0, 1.0)? }),
        Some("max-height") => {
            let o = o(&["items", "max", "unit"])?;
            let (max, unit) = length(o, "max", at)?;
            Ok(RuleKind::MaxHeight { items: selector(o.get("items"), &format!("{at}.items"))?, max, unit })
        }
        Some("open-side") => {
            let o = o(&["items", "min"])?;
            let min = match o.get("min") {
                None | Some(Value::Null) => 1.0,
                Some(_) => number(o, "min", at, 1.0, 4.0)?,
            };
            Ok(RuleKind::OpenSide { items: selector(o.get("items"), &format!("{at}.items"))?, min: min.round() as u8 })
        }
        Some("count") => {
            let o = o(&["items", "min", "max", "per"])?;
            let (min, max) = (count(o, "min", at)?, count(o, "max", at)?);
            if min.is_some() == max.is_some() {
                return Err(format!("{at} takes `min` or `max`, one of the two"));
            }
            let per = match o.get("per").filter(|v| !v.is_null()) {
                Some(v) => Some(selector(Some(v), &format!("{at}.per"))?),
                None => None,
            };
            Ok(RuleKind::Count { items: selector(o.get("items"), &format!("{at}.items"))?, min, max, per })
        }
        Some("containment") => containment(o(&["items", "holds", "capacity", "factor", "unit"])?, at),
        _ => Err(format!("{at}.type must be one of: {}", type_docs().iter().map(|(t, ..)| *t).collect::<Vec<_>>().join(", "))),
    }
}

impl Rule {
    /// Read one rule; `at` names it in errors (`rules[2]`).
    pub fn from_json(v: &Value, at: &str) -> Parsed<Rule> {
        let o = v.as_object().ok_or_else(|| format!("{at} must be an object"))?;
        let id = text(o, "id", at)?;
        if id.is_empty() || id.chars().count() > 80 {
            return Err(format!("{at}.id (1 to 80 characters) is required"));
        }
        Ok(Rule { kind: kind(v, at)?, citation: text(o, "citation", at)?, note: text(o, "note", at)?, id })
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        o.insert("type".into(), json!(self.kind.type_id()));
        match &self.kind {
            RuleKind::Separation { from, to, min, unit, measure, per } => {
                o.insert("from".into(), selector_json(from));
                o.insert("to".into(), to.iter().map(target_json).collect());
                o.insert("min".into(), json!(min));
                o.insert("unit".into(), json!(unit.id()));
                o.insert("measure".into(), json!(measure.id()));
                if let Some(p) = per {
                    o.insert("per".into(), json!({ "factor": p.factor, "of": p.of.id() }));
                }
            }
            RuleKind::OpenSide { items, min } => {
                o.insert("items".into(), selector_json(items));
                o.insert("min".into(), json!(min));
            }
            RuleKind::Count { items, min, max, per } => {
                o.insert("items".into(), selector_json(items));
                for (key, v) in [("min", min), ("max", max)] {
                    if let Some(v) = v {
                        o.insert(key.into(), json!(v));
                    }
                }
                if let Some(p) = per {
                    o.insert("per".into(), selector_json(p));
                }
            }
            RuleKind::Containment { items, holds, capacity, factor, unit } => {
                o.insert("items".into(), selector_json(items));
                o.insert("holds".into(), selector_json(holds));
                if let Some(c) = capacity {
                    o.insert("capacity".into(), json!({ "prop": c.prop, "unit": c.unit.id() }));
                }
                o.insert("factor".into(), json!(factor));
                o.insert("unit".into(), json!(unit.id()));
            }
            RuleKind::Setback { items, min, unit } => {
                o.insert("items".into(), selector_json(items));
                o.insert("min".into(), json!(min));
                o.insert("unit".into(), json!(unit.id()));
            }
            RuleKind::NoOverlap { items } | RuleKind::Clearance { items } => {
                o.insert("items".into(), selector_json(items));
            }
            RuleKind::Coverage { max } => {
                o.insert("max".into(), json!(max));
            }
            RuleKind::MaxHeight { items, max, unit } => {
                o.insert("items".into(), selector_json(items));
                o.insert("max".into(), json!(max));
                o.insert("unit".into(), json!(unit.id()));
            }
        }
        if !self.citation.is_empty() {
            o.insert("citation".into(), json!(self.citation));
        }
        if !self.note.is_empty() {
            o.insert("note".into(), json!(self.note));
        }
        Value::Object(o)
    }
}

fn selector_json(s: &Selector) -> Value {
    let mut o = Map::new();
    if let Some(k) = s.kind {
        o.insert("kind".into(), json!(k.id()));
    }
    if let Some(n) = &s.name {
        o.insert("name".into(), json!(n));
    }
    if !s.props.is_empty() {
        o.insert("props".into(), json!(s.props));
    }
    Value::Object(o)
}

fn target_json(t: &Target) -> Value {
    match t {
        Target::Boundary => json!("boundary"),
        Target::Items(s) => selector_json(s),
    }
}

impl RuleSet {
    /// Read a rule set: `{name?, rules: [...]}`, or the list of rules alone.
    pub fn from_json(v: &Value) -> Parsed<RuleSet> {
        let (name, list) = match v {
            Value::Array(a) => (String::new(), a),
            _ => {
                let o = object(v, "the rule set", &["name", "rules"])?;
                let list = o.get("rules").and_then(Value::as_array).ok_or("the rule set needs `rules`: a list of rules")?;
                (text(o, "name", "the rule set")?, list)
            }
        };
        if list.len() > MAX_RULES {
            return Err(format!("a rule set holds at most {MAX_RULES} rules"));
        }
        let mut set = RuleSet { name, rules: Vec::with_capacity(list.len()) };
        for (n, v) in list.iter().enumerate() {
            let rule = Rule::from_json(v, &format!("rules[{n}]"))?;
            if set.rule(&rule.id).is_some() {
                return Err(format!("rules[{n}].id \"{}\" is used twice", rule.id));
            }
            set.rules.push(rule);
        }
        Ok(set)
    }

    /// Read a rule set from JSON text, such as a `.rules.json` file.
    pub fn from_text(text: &str) -> Parsed<RuleSet> {
        if text.len() > MAX_JSON {
            return Err(format!("a rule set is at most {MAX_JSON} bytes of JSON"));
        }
        if text.trim().is_empty() {
            return Ok(RuleSet::default());
        }
        RuleSet::from_json(&serde_json::from_str::<Value>(text).map_err(|e| format!("not JSON: {e}"))?)
    }

    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "rules": self.rules.iter().map(Rule::to_json).collect::<Vec<_>>() })
    }

    /// The set as JSON text; empty for an empty set.
    pub fn to_text(&self) -> String {
        if self.is_empty() { String::new() } else { self.to_json().to_string() }
    }
}

/// The rule types: name, what it checks, and its own keys (besides `id`, `type`, `citation` and
/// `note`).
pub fn type_docs() -> &'static [(&'static str, &'static str, &'static str)] {
    &[
        (
            "separation",
            "Each `from` item is at least `min` from every `to` item, and from the plot boundary when \"boundary\" is a target.",
            "from: selector, to: \"boundary\" | selector | [..], min: number, unit: m|mm|cm|ft|in, measure?: \"edge\" (default) | \"centre\" of the from item, \
             per?: {factor: number | \"1/6\", of: sum-of-diameters | larger-diameter | smaller-diameter} for round items: the larger of min and per holds",
        ),
        (
            "setback",
            "Each item is inside the plot and at least `min` from its boundary.",
            "items?: selector, min: number (0 = inside is enough), unit",
        ),
        (
            "no-overlap",
            "No two items share plan area and level. Items that touch pass; so does an item wholly inside a building.",
            "items?: selector",
        ),
        ("clearance", "The clear strip each item asks for (its own clearance) is free of other items.", "items?: selector"),
        ("coverage", "The buildings' footprints over the plot area are at most `max`.", "max: ratio from 0 to 1"),
        ("max-height", "The top of each item (base level plus height) is at most `max` above the datum.", "items?: selector, max: number, unit"),
        (
            "open-side",
            "Each item has at least `min` of its four sides open: no other of the items stands beside it there.",
            "items?: selector, min?: 1 to 4 (default 1)",
        ),
        (
            "count",
            "The number of items is at least `min` or at most `max`; with `per`, that many for each item `per` matches.",
            "items?: selector, min | max: number, per?: selector",
        ),
        (
            "containment",
            "Each containment holds `factor` times its largest item: its area times its wall height, less what the other items in it displace below the wall.",
            "items?: selector among the containments, holds?: selector of what counts in them, capacity?: {prop, unit} (default: each item's footprint times its height), \
             factor?: number (default 1), unit: m3|l|ft3|gal|bbl",
        ),
    ]
}
