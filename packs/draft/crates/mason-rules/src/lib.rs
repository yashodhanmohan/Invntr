//! MasonCraft factory rules: a rule set is data the architect writes, and a check measures the
//! site against it.
//!
//! MasonCraft ships rule *types*; the values, the items they apply to and the citation come from
//! the rule set. A rule set is JSON, kept in the drawing and in standalone `.rules.json` files:
//!
//! ```json
//! { "name": "Yard rules",
//!   "rules": [
//!     { "id": "spout-25", "type": "separation", "from": { "name": "*fill spout*" },
//!       "to": [{ "kind": "building" }, "boundary"], "min": 25, "unit": "ft",
//!       "citation": "29 CFR 1910.106(f)(3)(i)" } ] }
//! ```
//!
//! [`check`] never decides more than the rule says: a rule that finds nothing to measure is
//! reported as not checked, not as passed.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod check;
pub mod measure;
mod parse;
pub mod program;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use bench_mason_scene::{Item, Kind};

pub use check::{Check, Contained, Party, Report, RuleResult, Site, Status, check, contained, gap_from, gap_to_boundary, item_overlap, shape};
pub use parse::type_docs;

/// The most rules in one set.
pub const MAX_RULES: usize = 1_000;
/// The longest id, name, citation or note, in characters.
pub const MAX_TEXT: usize = 500;
/// The largest rule set as JSON text, in bytes.
pub const MAX_JSON: usize = 1_000_000;

/// A length unit a rule's value is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LengthUnit {
    Metre,
    Millimetre,
    Centimetre,
    Foot,
    Inch,
}

impl LengthUnit {
    pub const ALL: [LengthUnit; 5] = [LengthUnit::Metre, LengthUnit::Millimetre, LengthUnit::Centimetre, LengthUnit::Foot, LengthUnit::Inch];

    pub fn id(self) -> &'static str {
        match self {
            LengthUnit::Metre => "m",
            LengthUnit::Millimetre => "mm",
            LengthUnit::Centimetre => "cm",
            LengthUnit::Foot => "ft",
            LengthUnit::Inch => "in",
        }
    }

    /// One of this unit in metres.
    pub fn metres(self) -> f64 {
        match self {
            LengthUnit::Metre => 1.0,
            LengthUnit::Millimetre => 0.001,
            LengthUnit::Centimetre => 0.01,
            LengthUnit::Foot => 0.3048,
            LengthUnit::Inch => 0.0254,
        }
    }

    pub fn parse(t: &str) -> Option<LengthUnit> {
        LengthUnit::ALL.into_iter().find(|u| u.id().eq_ignore_ascii_case(t.trim()))
    }
}

/// A volume unit a rule's capacities are written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeUnit {
    CubicMetre,
    Litre,
    CubicFoot,
    /// The US gallon.
    Gallon,
    /// The oil barrel, 42 US gallons.
    Barrel,
}

impl VolumeUnit {
    pub const ALL: [VolumeUnit; 5] = [VolumeUnit::CubicMetre, VolumeUnit::Litre, VolumeUnit::CubicFoot, VolumeUnit::Gallon, VolumeUnit::Barrel];

    pub fn id(self) -> &'static str {
        match self {
            VolumeUnit::CubicMetre => "m3",
            VolumeUnit::Litre => "l",
            VolumeUnit::CubicFoot => "ft3",
            VolumeUnit::Gallon => "gal",
            VolumeUnit::Barrel => "bbl",
        }
    }

    /// One of this unit in cubic metres.
    pub fn cubic_metres(self) -> f64 {
        match self {
            VolumeUnit::CubicMetre => 1.0,
            VolumeUnit::Litre => 0.001,
            VolumeUnit::CubicFoot => 0.028_316_846_592,
            VolumeUnit::Gallon => 0.003_785_411_784,
            VolumeUnit::Barrel => 0.158_987_294_928,
        }
    }

    pub fn parse(t: &str) -> Option<VolumeUnit> {
        VolumeUnit::ALL.into_iter().find(|u| u.id().eq_ignore_ascii_case(t.trim()))
    }
}

/// Which items a rule applies to. Every part that is given must match; an empty selector takes
/// every item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selector {
    pub kind: Option<Kind>,
    /// A pattern for the item's name: `*` stands for any run of characters, `?` for one. Letter
    /// case is ignored.
    pub name: Option<String>,
    /// Properties the item must have, each as a pattern for its value (`*` for any value), or a
    /// comparison with a number (`>50000`, `<=3`, `=2`).
    pub props: BTreeMap<String, String>,
}

impl Selector {
    pub fn matches(&self, item: &Item) -> bool {
        self.kind.is_none_or(|k| k == item.kind)
            && self.name.as_deref().is_none_or(|p| glob(p, item.name.trim()))
            && self.props.iter().all(|(k, p)| item.props.get(k).is_some_and(|v| value_matches(p, v)))
    }
}

/// A number as people write one in a property: digits with optional thousands commas.
pub fn prop_number(text: &str) -> Option<f64> {
    text.trim().replace(',', "").parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Whether a property's value meets a selector's pattern: a comparison with a number when the
/// pattern starts with `>`, `>=`, `<`, `<=` or `=` and a number follows, else a name pattern.
pub fn value_matches(pattern: &str, value: &str) -> bool {
    let p = pattern.trim();
    let compare: [(&str, fn(f64, f64) -> bool); 5] =
        [(">=", |v, n| v >= n), ("<=", |v, n| v <= n), (">", |v, n| v > n), ("<", |v, n| v < n), ("=", |v, n| v == n)];
    for (op, holds) in compare {
        if let Some(n) = p.strip_prefix(op).and_then(prop_number) {
            return prop_number(value).is_some_and(|v| holds(v, n));
        }
    }
    glob(p, value)
}

/// Whether `text` matches `pattern` (`*`, `?`), ignoring letter case.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.trim().chars().flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let (mut pi, mut ti) = (0, 0);
    // Where to go back to when a `*` has to take one more character.
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some(c) if *c == '?' || t.get(ti) == Some(c) => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    p.iter().skip(pi).all(|c| *c == '*')
}

/// What a separation is measured to.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Items(Selector),
    /// The plot boundary.
    Boundary,
}

/// Where on the `from` item a separation is measured from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Measure {
    /// Its nearest edge.
    #[default]
    Edge,
    /// Its centre: for an item that stands for a point, such as a hydrant or a fill connection.
    Centre,
}

impl Measure {
    pub fn id(self) -> &'static str {
        match self {
            Measure::Edge => "edge",
            Measure::Centre => "centre",
        }
    }
}

/// What a separation that grows with the items is a multiple of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerOf {
    SumOfDiameters,
    LargerDiameter,
    SmallerDiameter,
}

impl PerOf {
    pub const ALL: [PerOf; 3] = [PerOf::SumOfDiameters, PerOf::LargerDiameter, PerOf::SmallerDiameter];

    pub fn id(self) -> &'static str {
        match self {
            PerOf::SumOfDiameters => "sum-of-diameters",
            PerOf::LargerDiameter => "larger-diameter",
            PerOf::SmallerDiameter => "smaller-diameter",
        }
    }

    /// The length for two diameters.
    pub fn of(self, a: f64, b: f64) -> f64 {
        match self {
            PerOf::SumOfDiameters => a + b,
            PerOf::LargerDiameter => a.max(b),
            PerOf::SmallerDiameter => a.min(b),
        }
    }
}

/// A separation that grows with the two items: `factor` times a length of the pair of round items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Per {
    pub factor: f64,
    pub of: PerOf,
}

/// Where a tank's capacity is read from: a property and the unit its number is in.
#[derive(Clone, Debug, PartialEq)]
pub struct Capacity {
    pub prop: String,
    pub unit: VolumeUnit,
}

/// What a rule checks.
#[derive(Clone, Debug, PartialEq)]
pub enum RuleKind {
    /// Each `from` item is at least `min` from every `to` item, and from the plot boundary when
    /// that is a target. With `per`, two round items are held to the larger of `min` and `per`.
    Separation { from: Selector, to: Vec<Target>, min: f64, unit: LengthUnit, measure: Measure, per: Option<Per> },
    /// Each item is inside the plot and at least `min` from its boundary.
    Setback { items: Selector, min: f64, unit: LengthUnit },
    /// No two items share plan area and level. Items that touch pass, and so does an item that
    /// stands wholly inside a building.
    NoOverlap { items: Selector },
    /// The clear strip each item asks for (its own clearance) is free of other items.
    Clearance { items: Selector },
    /// The buildings' footprints over the plot area are at most `max` (0 to 1).
    Coverage { max: f64 },
    /// The top of each item (its base level plus its height) is at most `max` above the datum.
    MaxHeight { items: Selector, max: f64, unit: LengthUnit },
    /// Each item has at least `min` of its four sides open: no other of the items stands beside
    /// it there. An item boxed in on every side can't be reached from outside the group.
    OpenSide { items: Selector, min: u8 },
    /// The number of items is at least `min` or at most `max`; with `per`, that many for each item
    /// `per` matches.
    Count { items: Selector, min: Option<f64>, max: Option<f64>, per: Option<Selector> },
    /// Each containment holds `factor` times its largest item: its area times its wall height,
    /// less what the other items in it displace below the wall.
    Containment { items: Selector, holds: Selector, capacity: Option<Capacity>, factor: f64, unit: VolumeUnit },
}

impl RuleKind {
    /// The name of the type in JSON.
    pub fn type_id(&self) -> &'static str {
        match self {
            RuleKind::Separation { .. } => "separation",
            RuleKind::Setback { .. } => "setback",
            RuleKind::NoOverlap { .. } => "no-overlap",
            RuleKind::Clearance { .. } => "clearance",
            RuleKind::Coverage { .. } => "coverage",
            RuleKind::MaxHeight { .. } => "max-height",
            RuleKind::OpenSide { .. } => "open-side",
            RuleKind::Count { .. } => "count",
            RuleKind::Containment { .. } => "containment",
        }
    }
}

/// One rule: what it checks, and where it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// Its name within the set.
    pub id: String,
    pub kind: RuleKind,
    /// The clause or standard the value comes from, as the architect cites it.
    pub citation: String,
    pub note: String,
}

/// The rules an architect checks a site against.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuleSet {
    pub name: String,
    pub rules: Vec<Rule>,
}

impl RuleSet {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.name.is_empty()
    }

    pub fn rule(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id.eq_ignore_ascii_case(id.trim()))
    }

    /// Add `rule`, in place of the rule with its id when there is one.
    pub fn put(&mut self, rule: Rule) -> Result<(), String> {
        let full = self.rules.len() >= MAX_RULES;
        match self.rules.iter_mut().find(|r| r.id.eq_ignore_ascii_case(&rule.id)) {
            Some(old) => *old = rule,
            None if full => return Err(format!("a rule set holds at most {MAX_RULES} rules")),
            None => self.rules.push(rule),
        }
        Ok(())
    }

    /// Take the rule with this id out; whether there was one.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.rules.len();
        self.rules.retain(|r| !r.id.eq_ignore_ascii_case(id.trim()));
        self.rules.len() != before
    }
}
