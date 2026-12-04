//! MasonCraft flow studies: what moves between the things on a site, and what that costs.
//!
//! A [`Study`] is data the architect writes, kept in the drawing as JSON: a from-to table of
//! flows between named things, and, for a study by tables, a set of fixed locations with the
//! distance between each two and an assignment of things to them.
//!
//! The cost of a layout is the sum of flow times distance. On a site the distance is measured
//! between item centres ([`Metric`]); in a study by tables it is read from the distance table.
//! [`search`] holds the two seeded searches: [`search::assign`] for an assignment to fixed
//! locations, and [`search::arrange`] for moving rectangles about a plot.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod parse;
pub mod search;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use bench_draft_geom::Vec2;

pub use parse::{Matrix, csv_matrix};

/// The most names in a study (things, or locations).
pub const MAX_NAMES: usize = 500;
/// The most flows in a from-to table.
pub const MAX_FLOWS: usize = 250_000;
/// The longest name or unit, in characters.
pub const MAX_TEXT: usize = 120;
/// The largest study as JSON text, in bytes.
pub const MAX_JSON: usize = 16_000_000;

/// How names are compared: trimmed, letter case ignored.
pub fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// How far apart two points count as being.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Metric {
    /// Along the axes: |dx| + |dy|, as loads travel along aisles.
    #[default]
    Rectilinear,
    /// The straight line.
    Straight,
}

impl Metric {
    pub fn id(self) -> &'static str {
        match self {
            Metric::Rectilinear => "rectilinear",
            Metric::Straight => "straight",
        }
    }

    pub fn parse(t: &str) -> Option<Metric> {
        match t.trim().to_ascii_lowercase().as_str() {
            "rectilinear" | "manhattan" => Some(Metric::Rectilinear),
            "straight" | "euclidean" => Some(Metric::Straight),
            _ => None,
        }
    }

    pub fn distance(self, a: Vec2, b: Vec2) -> f64 {
        match self {
            Metric::Rectilinear => (a.x - b.x).abs() + (a.y - b.y).abs(),
            // Not `hypot`: a square root of a sum is the same on every machine.
            Metric::Straight => ((a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y)).sqrt(),
        }
    }
}

/// One entry of a from-to table: how much moves from one thing to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    pub from: String,
    pub to: String,
    pub value: f64,
}

/// Fixed locations and the distance between each two, for a study by tables.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Locations {
    pub names: Vec<String>,
    /// `distances[i][j]`: from location `i` to location `j`.
    pub distances: Vec<Vec<f64>>,
    /// The unit of the distances, as the architect names it.
    pub unit: String,
}

impl Locations {
    pub fn index(&self, name: &str) -> Option<usize> {
        let k = key(name);
        self.names.iter().position(|n| key(n) == k)
    }

    pub fn distance(&self, from: usize, to: usize) -> f64 {
        self.distances.get(from).and_then(|row| row.get(to)).copied().unwrap_or(0.0)
    }
}

/// A flow study.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Study {
    /// The unit of the flows, as the architect names it (`trips/day`).
    pub unit: String,
    pub flows: Vec<Flow>,
    pub locations: Option<Locations>,
    /// Which location each thing is at, by name, for a study by tables.
    pub assignment: BTreeMap<String, String>,
}

impl Study {
    pub fn is_empty(&self) -> bool {
        self.flows.is_empty() && self.locations.is_none() && self.assignment.is_empty() && self.unit.is_empty()
    }

    /// The things the flows name, in the order they first appear.
    pub fn names(&self) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for n in self.flows.iter().flat_map(|f| [&f.from, &f.to]) {
            if seen.insert(key(n)) {
                out.push(n.trim().to_string());
            }
        }
        out
    }

    /// The flows as a square table over `names`: `[i][j]` is what moves from `names[i]` to
    /// `names[j]`. Flows between other names are left out.
    pub fn flow_matrix(&self, names: &[String]) -> Vec<Vec<f64>> {
        let index: BTreeMap<String, usize> = names.iter().enumerate().map(|(i, n)| (key(n), i)).collect();
        let mut m = vec![vec![0.0; names.len()]; names.len()];
        for f in &self.flows {
            if let (Some(i), Some(j)) = (index.get(&key(&f.from)), index.get(&key(&f.to)))
                && let Some(cell) = m.get_mut(*i).and_then(|row| row.get_mut(*j))
            {
                *cell += f.value;
            }
        }
        m
    }

    /// The location a thing is assigned to, as its index.
    pub fn location_of(&self, name: &str) -> Option<usize> {
        let k = key(name);
        let at = self.assignment.iter().find(|(n, _)| key(n) == k).map(|(_, l)| l)?;
        self.locations.as_ref()?.index(at)
    }
}

/// What one pair costs.
#[derive(Clone, Debug, PartialEq)]
pub struct PairCost {
    pub from: String,
    pub to: String,
    pub flow: f64,
    pub distance: f64,
}

impl PairCost {
    pub fn cost(&self) -> f64 {
        self.flow * self.distance
    }
}

/// The cost of a layout: the sum of flow times distance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Total {
    pub total: f64,
    /// Every pair with a flow, the dearest first.
    pub pairs: Vec<PairCost>,
    /// Names the flows use that the layout does not place: their flows are not in the total.
    pub missing: Vec<String>,
}

impl Total {
    fn of(mut pairs: Vec<PairCost>, missing: Vec<String>) -> Total {
        pairs.sort_by(|a, b| b.cost().total_cmp(&a.cost()));
        // Summed from the smallest up, so the total does not depend on the order of the flows.
        let total = pairs.iter().rev().map(PairCost::cost).sum();
        Total { total, pairs, missing }
    }
}

/// Which pairs a total counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pairs {
    /// The pairs of the from-to table, each times its flow.
    #[default]
    Flows,
    /// Every pair of things once, with a flow of one: the spread of the layout.
    All,
}

/// The cost of a layout on a site: `places` gives each thing's centre by name.
pub fn site_total(study: &Study, places: &[(String, Vec2)], metric: Metric, pairs: Pairs) -> Total {
    let at: BTreeMap<String, Vec2> = places.iter().map(|(n, p)| (key(n), *p)).collect();
    if pairs == Pairs::All {
        let mut out = Vec::new();
        for (i, (a, pa)) in places.iter().enumerate() {
            for (b, pb) in places.iter().skip(i + 1) {
                out.push(PairCost { from: a.trim().to_string(), to: b.trim().to_string(), flow: 1.0, distance: metric.distance(*pa, *pb) });
            }
        }
        return Total::of(out, Vec::new());
    }
    let mut out = Vec::new();
    let mut missing = std::collections::BTreeSet::new();
    for f in &study.flows {
        match (at.get(&key(&f.from)), at.get(&key(&f.to))) {
            (Some(a), Some(b)) => out.push(PairCost { from: f.from.clone(), to: f.to.clone(), flow: f.value, distance: metric.distance(*a, *b) }),
            (a, b) => {
                missing.extend([(a, &f.from), (b, &f.to)].into_iter().filter(|(p, _)| p.is_none()).map(|(_, n)| n.trim().to_string()));
            }
        }
    }
    Total::of(out, missing.into_iter().collect())
}

/// The cost of a study by tables: each flow times the distance between the locations its two
/// things are assigned to. `Err` without locations.
pub fn table_total(study: &Study) -> Result<Total, String> {
    let locations = study.locations.as_ref().ok_or("the study has no locations (flow.locations sets them)")?;
    let mut out = Vec::new();
    let mut missing = std::collections::BTreeSet::new();
    for f in &study.flows {
        match (study.location_of(&f.from), study.location_of(&f.to)) {
            (Some(a), Some(b)) => out.push(PairCost { from: f.from.clone(), to: f.to.clone(), flow: f.value, distance: locations.distance(a, b) }),
            (a, b) => {
                missing.extend([(a, &f.from), (b, &f.to)].into_iter().filter(|(p, _)| p.is_none()).map(|(_, n)| n.trim().to_string()));
            }
        }
    }
    Ok(Total::of(out, missing.into_iter().collect()))
}
