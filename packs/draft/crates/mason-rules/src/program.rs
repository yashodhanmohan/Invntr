//! The space programme: the area each space needs, and the statement of what the site provides.
//!
//! A programme is data the architect writes, kept in the drawing as JSON:
//!
//! ```json
//! { "unit": "m", "spaces": [ { "name": "Cutting", "width": 26, "depth": 19.5, "allowance": 20 },
//!                            { "name": "Stores", "area": 300 } ] }
//! ```
//!
//! A space's required area is its base area plus its allowance, a percentage for access and
//! working room. The statement sets that against the footprints of the items of the same name.

use bench_mason_scene::Item;
use bench_mason_scene::site::AreaUnit;
use serde_json::{Map, Value, json};

use crate::LengthUnit;

/// The most spaces in a programme.
pub const MAX_SPACES: usize = 10_000;
/// The largest allowance, in percent.
const MAX_ALLOWANCE: f64 = 1_000.0;

/// How a space's base area is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    /// In the programme's unit, squared.
    Area(f64),
    /// Two sides, in the programme's unit.
    Sides(f64, f64),
}

/// One space of the programme.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub name: String,
    pub size: Size,
    /// The allowance on top of the base area, in percent.
    pub allowance: f64,
}

impl Space {
    /// The base area in square metres.
    pub fn base_m2(&self, unit: LengthUnit) -> f64 {
        let m = unit.metres();
        match self.size {
            Size::Area(a) => a * m * m,
            Size::Sides(w, d) => w * d * m * m,
        }
    }

    /// The base area with its allowance, in square metres.
    pub fn required_m2(&self, unit: LengthUnit) -> f64 {
        self.base_m2(unit) * (1.0 + self.allowance / 100.0)
    }
}

/// The spaces a site must provide.
#[derive(Clone, Debug, PartialEq)]
pub struct Programme {
    /// The unit of the sides; areas are in its square.
    pub unit: LengthUnit,
    pub spaces: Vec<Space>,
}

fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

impl Programme {
    /// Read a programme: `{unit, spaces: [{name, area | width and depth, allowance?}]}`.
    pub fn from_json(v: &Value) -> Result<Programme, String> {
        let o = v.as_object().ok_or("the programme must be an object")?;
        if let Some(k) = o.keys().find(|k| !["unit", "spaces"].contains(&k.as_str())) {
            return Err(format!("the programme: unknown key `{k}` (known: unit, spaces)"));
        }
        let unit = o.get("unit").and_then(Value::as_str).and_then(LengthUnit::parse).ok_or("the programme's unit must be m, mm, cm, ft or in")?;
        let list = o
            .get("spaces")
            .and_then(Value::as_array)
            .filter(|l| l.len() <= MAX_SPACES)
            .ok_or_else(|| format!("the programme needs `spaces`: a list of at most {MAX_SPACES}"))?;
        let mut spaces: Vec<Space> = Vec::with_capacity(list.len());
        for (n, s) in list.iter().enumerate() {
            let space = space(s, &format!("spaces[{n}]"))?;
            if spaces.iter().any(|x| name_key(&x.name) == name_key(&space.name)) {
                return Err(format!("spaces[{n}].name \"{}\" is used twice", space.name));
            }
            spaces.push(space);
        }
        Ok(Programme { unit, spaces })
    }

    /// Read a programme from JSON text; `None` for no text.
    pub fn from_text(text: &str) -> Result<Option<Programme>, String> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        if text.len() > crate::MAX_JSON {
            return Err(format!("a programme is at most {} bytes of JSON", crate::MAX_JSON));
        }
        Programme::from_json(&serde_json::from_str::<Value>(text).map_err(|e| format!("not JSON: {e}"))?).map(Some)
    }

    pub fn to_json(&self) -> Value {
        let spaces: Vec<Value> = self
            .spaces
            .iter()
            .map(|s| {
                let mut o = Map::new();
                o.insert("name".into(), json!(s.name));
                match s.size {
                    Size::Area(a) => {
                        o.insert("area".into(), json!(a));
                    }
                    Size::Sides(w, d) => {
                        o.insert("width".into(), json!(w));
                        o.insert("depth".into(), json!(d));
                    }
                }
                o.insert("allowance".into(), json!(s.allowance));
                Value::Object(o)
            })
            .collect();
        json!({ "unit": self.unit.id(), "spaces": spaces })
    }
}

fn space(v: &Value, at: &str) -> Result<Space, String> {
    let o = v.as_object().ok_or_else(|| format!("{at} must be an object"))?;
    let known = ["name", "area", "width", "depth", "allowance"];
    if let Some(k) = o.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(format!("{at}: unknown key `{k}` (known: {})", known.join(", ")));
    }
    let name =
        o.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= 80 && !n.chars().any(char::is_control));
    let name = name.ok_or_else(|| format!("{at}.name (1 to 80 characters) is required"))?.to_string();
    let size = |key: &str| match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => {
            n.as_f64().filter(|x| x.is_finite() && *x > 0.0 && *x <= 1e12).map(Some).ok_or_else(|| format!("{at}.{key} must be a number above 0"))
        }
    };
    let size = match (size("area")?, size("width")?, size("depth")?) {
        (Some(a), None, None) => Size::Area(a),
        (None, Some(w), Some(d)) => Size::Sides(w, d),
        _ => return Err(format!("{at} takes `area`, or `width` and `depth`")),
    };
    let allowance = match o.get("allowance") {
        None | Some(Value::Null) => 0.0,
        Some(n) => n
            .as_f64()
            .filter(|x| x.is_finite() && (0.0..=MAX_ALLOWANCE).contains(x))
            .ok_or_else(|| format!("{at}.allowance must be a percentage from 0 to {MAX_ALLOWANCE}"))?,
    };
    Ok(Space { name, size, allowance })
}

/// One line of the area statement. Areas are in the statement's unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub base: f64,
    /// Percent.
    pub allowance: f64,
    pub required: f64,
    /// The footprints of the items of this name; `None` when the site has none.
    pub provided: Option<f64>,
    /// How many items have this name.
    pub items: usize,
}

impl Row {
    /// Whether the site provides the required area; `None` when nothing of this name is placed.
    pub fn met(&self) -> Option<bool> {
        self.provided.map(|p| p >= self.required * (1.0 - 1e-9))
    }
}

/// The area statement: what the programme asks for and what the site provides.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub unit: AreaUnit,
    pub rows: Vec<Row>,
    /// Placed items the programme does not name, each with its footprint.
    pub unprogrammed: Vec<(String, f64)>,
}

impl Statement {
    pub fn total(&self, of: impl Fn(&Row) -> f64) -> f64 {
        self.rows.iter().map(of).sum::<f64>() + 0.0
    }

    /// How many spaces are placed and too small, and how many are not placed.
    pub fn short_and_missing(&self) -> (usize, usize) {
        (self.rows.iter().filter(|r| r.met() == Some(false)).count(), self.rows.iter().filter(|r| r.provided.is_none()).count())
    }
}

/// The statement of `programme` against the site's items, in a drawing of `upm` units per metre.
pub fn statement(programme: &Programme, items: &[Item], upm: f64, unit: AreaUnit) -> Statement {
    let side = unit.side_metres();
    let from_m2 = |a: f64| a / (side * side);
    let area = |i: &Item| from_m2(i.area() / (upm * upm));
    let rows = programme
        .spaces
        .iter()
        .map(|s| {
            let named: Vec<&Item> = items.iter().filter(|i| name_key(&i.name) == name_key(&s.name)).collect();
            Row {
                name: s.name.clone(),
                base: from_m2(s.base_m2(programme.unit)),
                allowance: s.allowance,
                required: from_m2(s.required_m2(programme.unit)),
                provided: (!named.is_empty()).then(|| named.iter().map(|i| area(i)).sum()),
                items: named.len(),
            }
        })
        .collect();
    let unprogrammed = items
        .iter()
        .filter(|i| !programme.spaces.iter().any(|s| name_key(&s.name) == name_key(&i.name)))
        .map(|i| (i.name.trim().to_string(), area(i)))
        .collect();
    Statement { unit, rows, unprogrammed }
}
